//! A fake virtualenv on disk, for tests here and in `manage`.

use std::path::{Path, PathBuf};

pub fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub fn manifest(version: &str, deps: &str) -> String {
    format!(r#"{{"collection_info": {{"version": "{version}", "dependencies": {{{deps}}}}}}}"#)
}

fn dist(site: &Path, dir: &str, name: &str, version: &str, record: &[&str]) -> PathBuf {
    let d = site.join(dir);
    let meta = format!("Metadata-Version: 2.1\nName: {name}\nVersion: {version}\n\nName: no\n");
    write(&d.join("METADATA"), &meta);
    let mut rec: String = record.iter().map(|p| format!("{p},sha256=x,1\n")).collect();
    rec.push_str(&format!("{dir}/RECORD,,\n"));
    write(&d.join("RECORD"), &rec);
    d
}

/// A venv with ansible-core 2.19.4 and:
/// * acme.demo 1.0.0, a wheel; needs ansible.utils >=2.0.0 and
///   ansible.netcommon (not installed); requires_ansible >=2.15.0
/// * ansible.utils 1.5.0, unmanaged
/// * my.col 0.1.0, editable from `<root>/checkout`; needs acme.demo
/// * gone.x, a wheel whose files are missing
///
/// Returns (venv, checkout).
pub fn venv(root: &Path) -> (PathBuf, PathBuf) {
    let venv = root.join("venv");
    write(&venv.join("pyvenv.cfg"), "version_info = 3.12.4\n");
    let site = venv.join("lib/python3.12/site-packages");
    let core = "ansible_core-2.19.4.dist-info";
    dist(&site, core, "ansible-core", "2.19.4", &["ansible/x.py"]);

    let files = [
        "ansible_collections/acme/demo/MANIFEST.json",
        "ansible_collections/acme/demo/meta/runtime.yml",
    ];
    let name = "ansible-collection-acme-demo";
    let d = dist(
        &site,
        "ansible_collection_acme_demo-1.0.0.dist-info",
        name,
        "1.0.0",
        &files,
    );
    write(
        &d.join("apkg.json"),
        r#"{"reference": "galaxy/acme.demo:1.0.0", "digest": "x"}"#,
    );
    let demo = site.join("ansible_collections/acme/demo");
    let deps = r#""ansible.utils": ">=2.0.0", "ansible.netcommon": "*""#;
    write(&demo.join("MANIFEST.json"), &manifest("1.0.0", deps));
    write(
        &demo.join("meta/runtime.yml"),
        "requires_ansible: '>=2.15.0'\n",
    );

    let utils = site.join("ansible_collections/ansible/utils/MANIFEST.json");
    write(&utils, &manifest("1.5.0", ""));

    let checkout = root.join("checkout");
    let col = "version: 0.1.0\ndependencies:\n  acme.demo: '>=1.0.0'\n";
    write(&checkout.join("ansible_collections/my/col/galaxy.yml"), col);
    write(
        &checkout.join("ansible_collections/my/other/galaxy.yml"),
        "version: 9.9.9\n",
    );
    let pth = "ansible_collection_my_col.pth";
    let ed = "ansible_collection_my_col-0.1.0+editable.dist-info";
    dist(
        &site,
        ed,
        "ansible-collection-my-col",
        "0.1.0+editable",
        &[pth],
    );
    write(&site.join(pth), &format!("{}\n", checkout.display()));

    let gone = ["ansible_collections/gone/x/MANIFEST.json"];
    let gd = "ansible_collection_gone_x-1.0.0.dist-info";
    dist(&site, gd, "ansible-collection-gone-x", "1.0.0", &gone);
    dist(&site, "six-1.16.0.dist-info", "six", "1.16.0", &["six.py"]);
    (venv, checkout)
}
