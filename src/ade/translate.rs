//! ade options → the `apkg` command line.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::args::{AdeCommand, InstallOpts, IsolationMode, Level1, Level2};
use super::{Env, Resolved};

/// The `apkg` command line for an ade command (`argv[0]` is `apkg`).
/// `inspect` maps to `check` here; [`super::inspect`] produces its output.
pub fn translate(
    command: &AdeCommand,
    res: &Resolved,
    env: &Env,
    cwd: &Path,
) -> Result<Vec<String>> {
    let mut a: Vec<String> = vec!["apkg".into()];
    for _ in 0..res.verbose.min(3) {
        a.push("-v".into());
    }
    let installer = if res.uv { "auto" } else { "pip" };
    match command {
        AdeCommand::List(l1) => sub(&mut a, "list", l1, env),
        AdeCommand::Tree(l1) => sub(&mut a, "tree", l1, env),
        AdeCommand::Check(l1) | AdeCommand::Inspect(l1) => {
            sub(&mut a, "check", l1, env);
            a.push(format!("--installer={installer}"));
        }
        AdeCommand::Uninstall(l2) => {
            let names = uninstall_names(l2, cwd)?;
            if names.is_empty() {
                bail!("nothing to uninstall: name a collection or pass -r FILE");
            }
            sub(&mut a, "uninstall", &l2.level1, env);
            a.push(format!("--installer={installer}"));
            a.push("--".into());
            a.extend(names);
        }
        AdeCommand::Install(i) => install(&mut a, i, installer, env)?,
    }
    Ok(a)
}

/// `--venv`, else `$VIRTUAL_ENV`, else `.venv`, as ade.
pub(super) fn venv(l1: &Level1, env: &Env) -> PathBuf {
    l1.venv
        .clone()
        .or_else(|| {
            env.virtual_env
                .as_deref()
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from(".venv"))
}

fn sub(a: &mut Vec<String>, name: &str, l1: &Level1, env: &Env) {
    a.push(name.into());
    a.push(format!("--venv={}", venv(l1, env).display()));
}

fn install(a: &mut Vec<String>, i: &InstallOpts, installer: &str, env: &Env) -> Result<()> {
    let l2 = &i.level2;
    if i.editable && l2.specifiers.len() > 1 {
        bail!("Editable can only be used with a single collection specifier.");
    }
    if i.editable && l2.requirement.is_some() {
        bail!("Editable can not be used with a requirements file.");
    }
    if l2.specifiers.is_empty() && l2.requirement.is_none() {
        bail!("install needs a collection specifier or a requirements file (-r)");
    }
    sub(a, "install", &l2.level1, env);
    if let Some(r) = &l2.requirement {
        if !r.exists() {
            bail!("Requirements file not found: {}", r.display());
        }
        a.push(format!("--requirements-file={}", r.display()));
    }
    for s in l2.specifiers.iter().filter(|_| i.editable) {
        a.push(format!("--editable={s}"));
    }
    if let Some(v) = &i.ansible_core_version {
        a.push(format!("--ansible-core={v}"));
    }
    if let Some(p) = &i.python {
        a.push(format!("--python={p}"));
    }
    let seed = super::pair(i.seed, i.no_seed, env.ade_seed.as_deref(), true);
    match (&i.ansible_dev_tools_version, seed) {
        (Some(v), true) => a.push(format!("--with=ansible-dev-tools=={v}")),
        (None, true) => a.push("--seed".into()),
        (_, false) => {}
    }
    if l2.level1.system_site_packages {
        a.push("--system-site-packages".into());
    }
    a.push(format!("--installer={installer}"));
    let mode = match i.isolation_mode {
        IsolationMode::Restrictive => "restrictive",
        IsolationMode::Cfg => "cfg",
        IsolationMode::None => "none",
    };
    a.push(format!("--isolation={mode}"));
    if !i.editable && !l2.specifiers.is_empty() {
        // Positional targets last, after `--`, so none reads as an option.
        a.push("--".into());
        a.extend(l2.specifiers.iter().cloned());
    }
    Ok(())
}

/// Collection names for `uninstall`: `ns.name` as given (a version
/// specifier dropped), a checkout path read from its galaxy.yml, and the
/// collections listed in `-r FILE`.
pub fn uninstall_names(l2: &Level2, cwd: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for s in &l2.specifiers {
        let path = s.split_once('[').map_or(s.as_str(), |(p, _)| p);
        let dir = cwd.join(path);
        if dir.join("galaxy.yml").is_file() {
            out.push(galaxy_fqcn(&dir)?);
        } else {
            let end = s
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
                .unwrap_or(s.len());
            out.push(s[..end].to_owned());
        }
    }
    if let Some(r) = &l2.requirement {
        let text =
            std::fs::read_to_string(r).with_context(|| format!("reading {}", r.display()))?;
        out.extend(requirement_names(&text)?);
    }
    out.dedup();
    Ok(out)
}

fn galaxy_fqcn(dir: &Path) -> Result<String> {
    let file = dir.join("galaxy.yml");
    let text =
        std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    let v: yaml_serde::Value =
        yaml_serde::from_str(&text).with_context(|| format!("parsing {}", file.display()))?;
    let field = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    match (field("namespace"), field("name")) {
        (Some(ns), Some(name)) => Ok(format!("{ns}.{name}")),
        _ => bail!("{}: namespace or name missing", file.display()),
    }
}

/// `ns.name` of each collection in a requirements.yml (either form).
fn requirement_names(text: &str) -> Result<Vec<String>> {
    let v: yaml_serde::Value =
        yaml_serde::from_str(text).context("parsing the requirements file")?;
    let list = v.get("collections").cloned().unwrap_or(v);
    let Some(items) = list.as_sequence() else {
        return Ok(Vec::new());
    };
    Ok(items
        .iter()
        .filter_map(|e| {
            e.as_str()
                .map(str::to_owned)
                .or_else(|| e.get("name")?.as_str().map(str::to_owned))
        })
        .map(|n| n.split_whitespace().next().unwrap_or_default().to_owned())
        .filter(|n| n.split('.').count() == 2 && !n.contains('/'))
        .collect())
}
