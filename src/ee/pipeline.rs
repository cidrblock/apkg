//! Building EEs: the side-effecting half of [`crate::ee`] up to the local
//! image and its catalog. Publishing lives in [`super::publish`].

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result};

use super::{
    CONTEXT_DIR, Target, build_annotations, build_command, create_args, introspect_command,
};
use crate::catalog::{self, EeCatalog};
use crate::config::Registry;
use crate::detect::EeProject;
use crate::platform::Platform;
use crate::report::{ImageReport, Report};
use crate::runner::HostFacts;
use crate::ui;
use crate::workspace::{self, Workspace};

/// One locally built image: the native build, or one platform of a
/// multi-platform build.
#[derive(Debug, Clone)]
pub struct BuiltImage {
    /// `None` for a native build without explicit platforms.
    pub platform: Option<Platform>,
    /// Local image reference (also the push destination).
    pub image: String,
    /// Tag part of `image`.
    pub tag: String,
    pub catalog: Option<EeCatalog>,
    pub catalog_path: Option<PathBuf>,
}

/// A locally built EE.
#[derive(Debug, Clone)]
pub struct BuiltEe {
    pub target: Target,
    pub images: Vec<BuiltImage>,
}

impl BuiltEe {
    /// True when built for explicit platforms (published as an index).
    pub fn multi_platform(&self) -> bool {
        self.images.iter().any(|i| i.platform.is_some())
    }

    /// Fill the local-output parts of `report`.
    pub fn describe(&self, report: &mut Report) {
        if self.multi_platform() {
            report.images = self
                .images
                .iter()
                .filter_map(|i| {
                    i.platform.as_ref().map(|p| ImageReport {
                        platform: p.to_string(),
                        local: i.image.clone(),
                        catalog: i.catalog_path.as_ref().map(|c| c.display().to_string()),
                    })
                })
                .collect();
        } else if let Some(i) = self.images.first() {
            report.local = Some(i.image.clone());
            report.catalog = i.catalog_path.as_ref().map(|p| p.display().to_string());
        }
    }
}

/// What to build: platform, local image reference and tag.
pub(super) fn plan(
    target: &Target,
    platforms: &[Platform],
) -> Vec<(Option<Platform>, String, String)> {
    if platforms.is_empty() {
        return vec![(None, target.image.clone(), target.tag.clone())];
    }
    platforms
        .iter()
        .map(|p| {
            let tag = target.platform_tag(p);
            (Some(p.clone()), target.image_with_tag(&tag), tag)
        })
        .collect()
}

/// Generate the build context once, build the image on the host for each
/// platform (natively when `platforms` is empty), and unless
/// `introspect_image` is false catalog each image into `.apkg-out/`
/// (`catalog.json`, or `catalog-<arch>.json` per platform). The intermediate
/// context is removed unless `keep_context`.
pub fn build(
    ws: &Workspace,
    project: &EeProject,
    registry: Option<&Registry>,
    tag: Option<&str>,
    platforms: &[Platform],
    introspect_image: bool,
    keep_context: bool,
) -> Result<BuiltEe> {
    let target = Target::resolve(&ws.config, &ws.root, registry, tag)?;
    let context = ws.ensure_out_dir()?.join(CONTEXT_DIR);
    workspace::remove_dir_if_exists(&context)?;

    let args = create_args(&project.file);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let step = ui::step("Generating build context");
    ws.tool("ansible-builder", &args).run()?;
    step.done_with("ansible-builder");

    let annotations = build_annotations(
        &ws.config.ee,
        &target,
        &ws.base_annotations(&workspace::now_rfc3339()),
    );
    let mut images = Vec::new();
    let mut built = Ok(());
    for (platform, image, tag) in plan(&target, platforms) {
        let title = match &platform {
            Some(p) => format!("Building {image} ({p})"),
            None => format!("Building {image}"),
        };
        let step = ui::step(title);
        let run = build_command(&ws.root, &image, platform.as_ref(), &annotations).run();
        if let Err(e) = run {
            drop(step);
            built = Err(match &platform {
                Some(p) => e.context(format!(
                    "building for {p}; a non-native platform needs qemu-user-static \
                     (binfmt_misc) on the host, see `apkg doctor`"
                )),
                None => e,
            });
            break;
        }
        step.done();
        images.push(BuiltImage {
            platform,
            image,
            tag,
            catalog: None,
            catalog_path: None,
        });
    }
    if !keep_context {
        workspace::remove_dir_if_exists(&context)?;
    }
    built?;

    if introspect_image {
        for img in &mut images {
            let title = match &img.platform {
                Some(p) => format!("Inspecting contents ({p})"),
                None => "Inspecting contents".to_owned(),
            };
            let step = ui::step(title);
            let mut catalog = introspect_platform(&img.image, false, img.platform.as_ref())?;
            step.done_with(&catalog_summary(&catalog));
            let path = match &img.platform {
                None => ws.write_catalog(&catalog)?,
                Some(p) => {
                    catalog.platform = Some(p.to_string());
                    ws.write_catalog_as(&workspace::platform_catalog_file(&p.suffix()), &catalog)?
                }
            };
            img.catalog = Some(catalog);
            img.catalog_path = Some(path);
        }
    }
    Ok(BuiltEe { target, images })
}

/// One-line summary of a catalog for progress output.
pub(crate) fn catalog_summary(c: &EeCatalog) -> String {
    let plural = |n: usize, one: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {one}s")
        }
    };
    format!(
        "ansible-core {} · {} · {} · {}",
        c.ansible.core_version,
        plural(c.ansible.collections.len(), "collection"),
        plural(c.python.packages.len(), "Python package"),
        plural(c.system_packages.len(), "system package"),
    )
}

/// Run the embedded introspection script inside `image` and parse its
/// catalog. With `pull`, a missing image is pulled first.
pub fn introspect(image: &str, pull: bool) -> Result<EeCatalog> {
    introspect_platform(image, pull, None)
}

/// [`introspect`] for one platform variant of `image`.
pub fn introspect_platform(
    image: &str,
    pull: bool,
    platform: Option<&Platform>,
) -> Result<EeCatalog> {
    let mut script = tempfile::Builder::new()
        .prefix("apkg-introspect-")
        .suffix(".py")
        .tempfile()
        .context("creating introspection script")?;
    script.write_all(catalog::INTROSPECT_PY.as_bytes())?;
    script.flush()?;
    make_world_readable(script.path())?;
    let stdout =
        introspect_command(image, script.path(), HostFacts::detect(), pull, platform).output()?;
    catalog::parse_introspection(&stdout).with_context(|| match platform {
        Some(p) => format!("introspecting {image} ({p})"),
        None => format!("introspecting {image}"),
    })
}

/// The EE's user is rarely the invoking user, so the mounted script must be
/// readable by everyone. It contains no secrets.
#[cfg(unix)]
fn make_world_readable(path: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))?;
    Ok(())
}

#[cfg(not(unix))]
fn make_world_readable(_: &std::path::Path) -> Result<()> {
    Ok(())
}
