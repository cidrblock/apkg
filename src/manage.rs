//! `apkg list`, `tree`, `check` and `uninstall`: managing what is
//! installed, from the [`crate::inventory`].

pub mod check;
pub mod list;
pub mod tree;
pub mod uninstall;

use std::path::Path;

use anyhow::{Result, bail};

use crate::inventory::Location;

/// The location from `--venv` / `-p`, else `$VIRTUAL_ENV`, else `./.venv`.
pub fn location(
    venv: Option<&Path>,
    collections_path: Option<&Path>,
    virtual_env: Option<&str>,
    cwd: &Path,
) -> Result<Location> {
    match (venv, collections_path) {
        (Some(_), Some(_)) => bail!("pass --venv or -p, not both"),
        (Some(v), None) => Ok(Location::Venv(v.to_path_buf())),
        (None, Some(p)) => Ok(Location::CollectionsPath(p.to_path_buf())),
        (None, None) => match crate::install::venv::default_venv(virtual_env, cwd) {
            Some(v) => Ok(Location::Venv(v)),
            None => {
                bail!("no virtualenv: activate one, create ./.venv, or pass --venv DIR or -p DIR")
            }
        },
    }
}

/// Collections elsewhere on ansible-core's path that hide the ones here.
pub fn shadows(inv: &crate::inventory::Inventory, cwd: &Path) -> Vec<crate::isolation::Shadow> {
    let Ok(inputs) = crate::galaxy::ansible_cfg::Inputs::from_env(cwd) else {
        return Vec::new();
    };
    let sp = crate::isolation::SearchPath::resolve(&inputs, cwd);
    crate::isolation::shadows(&sp, inv.location.dest(), &inv.versions())
}

#[cfg(test)]
mod tests;
