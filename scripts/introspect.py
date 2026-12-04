"""apkg EE introspection script.

Embedded into the apkg binary and run inside a freshly built execution
environment. Prints a catalog of the OS, Python packages, Ansible
collections and system packages as JSON between sentinel markers.

Compatibility contract: Python 3.8 through 3.13+, standard library only,
no ``X | Y`` unions, no walrus-dependent logic, no f-string ``=`` specifiers.
"""

import datetime
import json
import os
import platform
import subprocess
import sys

SCHEMA_VERSION = "1.0"
BEGIN = "---BEGIN_APKG_INTROSPECT---"
END = "---END_APKG_INTROSPECT---"
REEXEC_GUARD = "APKG_INTROSPECT_REEXEC"
DEFAULT_COLLECTION_PATHS = [
    "/usr/share/ansible/collections",
    os.path.expanduser("~/.ansible/collections"),
]


def read_os_release(path="/etc/os-release"):
    info = {}
    try:
        with open(path) as handle:
            for line in handle:
                line = line.strip()
                if not line or line.startswith("#") or "=" not in line:
                    continue
                key, value = line.split("=", 1)
                info[key] = value.strip().strip('"').strip("'")
    except (IOError, OSError):
        pass
    return {
        "name": info.get("NAME", ""),
        "version_id": info.get("VERSION_ID", ""),
        "pretty_name": info.get("PRETTY_NAME", ""),
    }


def python_packages():
    packages = {}
    try:
        from importlib import metadata  # Python 3.8+
    except ImportError:  # pragma: no cover - defensive
        return []
    for dist in metadata.distributions():
        try:
            name = dist.metadata["Name"]
        except Exception:  # noqa: BLE001 - broken metadata must not abort
            name = None
        if not name:
            continue
        key = name.lower().replace("_", "-")
        packages[key] = {"name": name, "version": dist.version}
    return [packages[k] for k in sorted(packages)]


def collection_paths():
    raw = os.environ.get("ANSIBLE_COLLECTIONS_PATH") or os.environ.get(
        "ANSIBLE_COLLECTIONS_PATHS"
    )
    paths = []
    if raw:
        paths.extend(p for p in raw.split(os.pathsep) if p)
    for default in DEFAULT_COLLECTION_PATHS:
        if default not in paths:
            paths.append(default)
    for entry in sys.path:
        candidate = os.path.join(entry, "ansible_collections")
        if os.path.isdir(candidate):
            paths.append(entry)
    return paths


def walk_collections(paths):
    found = {}
    for base in paths:
        root = base
        if os.path.basename(os.path.normpath(base)) != "ansible_collections":
            root = os.path.join(base, "ansible_collections")
        if not os.path.isdir(root):
            continue
        for namespace in sorted(os.listdir(root)):
            ns_dir = os.path.join(root, namespace)
            if not os.path.isdir(ns_dir):
                continue
            for name in sorted(os.listdir(ns_dir)):
                coll_dir = os.path.join(ns_dir, name)
                manifest = os.path.join(coll_dir, "MANIFEST.json")
                if not os.path.isfile(manifest):
                    continue
                try:
                    with open(manifest) as handle:
                        info = json.load(handle).get("collection_info", {})
                except (IOError, OSError, ValueError):
                    continue
                key = (namespace, name)
                if key in found:  # first match on the search path wins
                    continue
                found[key] = {
                    "namespace": info.get("namespace", namespace),
                    "name": info.get("name", name),
                    "version": info.get("version", ""),
                    "path": coll_dir,
                }
    return [found[k] for k in sorted(found)]


def galaxy_list_fallback():
    try:
        output = subprocess.check_output(
            ["ansible-galaxy", "collection", "list", "--format", "json"],
            stderr=subprocess.DEVNULL,
        )
        data = json.loads(output.decode("utf-8"))
    except (OSError, subprocess.CalledProcessError, ValueError):
        return []
    found = {}
    for path, collections in sorted(data.items()):
        for fqcn, details in sorted(collections.items()):
            if "." not in fqcn:
                continue
            namespace, name = fqcn.split(".", 1)
            if (namespace, name) in found:
                continue
            found[(namespace, name)] = {
                "namespace": namespace,
                "name": name,
                "version": (details or {}).get("version", ""),
                "path": os.path.join(path, namespace, name),
            }
    return [found[k] for k in sorted(found)]


def system_packages():
    commands = [
        ["rpm", "-qa", "--queryformat", "%{NAME}\t%{VERSION}-%{RELEASE}\n"],
        ["dpkg-query", "-W", "-f", "${Package}\t${Version}\n"],
        ["apk", "list", "--installed"],
    ]
    for command in commands:
        try:
            output = subprocess.check_output(command, stderr=subprocess.DEVNULL)
        except (OSError, subprocess.CalledProcessError):
            continue
        packages = {}
        for line in output.decode("utf-8", "replace").splitlines():
            if command[0] == "apk":
                # e.g. "musl-1.2.4-r2 x86_64 {musl} (MIT) [installed]"
                token = line.split(" ", 1)[0]
                parts = token.rsplit("-", 2)
                if len(parts) == 3:
                    packages[parts[0]] = parts[1] + "-" + parts[2]
                continue
            if "\t" in line:
                name, version = line.split("\t", 1)
                packages[name] = version
        return [{"name": k, "version": packages[k]} for k in sorted(packages)]
    return []


def core_version(packages):
    for package in packages:
        if package["name"].lower() in ("ansible-core", "ansible-base"):
            return package["version"]
    try:
        from ansible.release import __version__  # type: ignore

        return __version__
    except ImportError:
        return ""


def ansible_interpreter():
    """Interpreter that runs ``ansible``, from a console script's shebang.

    ``python3`` on PATH is often the OS Python while ansible-core lives in
    another one (e.g. /usr/bin/python3.11 on a RHEL 9 base).
    """
    for directory in os.environ.get("PATH", "").split(os.pathsep):
        for tool in ("ansible-galaxy", "ansible"):
            candidate = os.path.join(directory, tool)
            try:
                with open(candidate, "rb") as handle:
                    first = handle.readline().decode("utf-8", "replace").strip()
            except (IOError, OSError):
                continue
            if not first.startswith("#!"):
                continue
            parts = first[2:].split()
            if parts and os.path.basename(parts[0]) == "env" and len(parts) > 1:
                return parts[1]
            if parts:
                return parts[0]
    return None


def reexec_under_ansible_python():
    """Re-run this script under ansible's interpreter if ours lacks ansible."""
    if os.environ.get(REEXEC_GUARD):
        return
    try:
        import ansible  # noqa: F401
        return
    except ImportError:
        pass
    interpreter = ansible_interpreter()
    # Compare unresolved paths: a venv python is a symlink to its base
    # interpreter but has different site-packages.
    if not interpreter or os.path.abspath(interpreter) == os.path.abspath(sys.executable):
        return
    os.environ[REEXEC_GUARD] = "1"
    try:
        os.execvp(interpreter, [interpreter, os.path.abspath(__file__)] + sys.argv[1:])
    except OSError:
        return


def main():
    reexec_under_ansible_python()
    packages = python_packages()
    collections = walk_collections(collection_paths())
    if not collections:
        collections = galaxy_list_fallback()
    catalog = {
        "schema_version": SCHEMA_VERSION,
        "collected_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "os": read_os_release(),
        "python": {"version": platform.python_version(), "packages": packages},
        "ansible": {"core_version": core_version(packages), "collections": collections},
        "system_packages": system_packages(),
    }
    sys.stdout.write("\n" + BEGIN + "\n")
    sys.stdout.write(json.dumps(catalog, sort_keys=True))
    sys.stdout.write("\n" + END + "\n")
    sys.stdout.flush()
    return 0


if __name__ == "__main__":
    sys.exit(main())
