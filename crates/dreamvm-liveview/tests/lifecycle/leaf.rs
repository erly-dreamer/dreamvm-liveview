//! Builds leaf crates the way `dreamvm dev` does and loads them.

use std::path::{Path, PathBuf};

use dreamvm_host_runtime::dev_reload::{
    DevCrateReloadReport, DevReloadError, DevReloadRegistry, build_dev_leaf_cdylib,
    parse_leaf_manifest,
};

pub struct Leaves {
    /// DreamVM SDK sources supplied by the host.
    sdk_crates: PathBuf,
    /// The LiveView crate built into the leaf.
    liveview: PathBuf,
    /// Cargo artifacts, shared by every instance.
    target: PathBuf,
    project: PathBuf,
    registry: DevReloadRegistry,
}

impl Leaves {
    /// The leaf crates of one project, loaded by a registry of their own.
    pub fn new(liveview: &Path, scratch: &Path, project: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("liveview-leaves");
        let liveview = liveview.canonicalize().unwrap();
        let sdk_crates = std::env::var_os("DREAMVM_DEV_CRATES_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| liveview.join("../../../dreamvm/crates"));
        let sdk_crates = sdk_crates.canonicalize().unwrap_or_else(|error| {
            panic!(
                "cannot open DreamVM SDK at {}: {error}",
                sdk_crates.display()
            )
        });
        Self {
            sdk_crates,
            liveview,
            target: root.join("target"),
            project: root.join(project),
            registry: DevReloadRegistry::new(scratch.join(project)),
        }
    }

    /// Writes, builds, and loads the crate `name`.
    pub fn load(
        &self,
        name: &str,
        files: &[(&str, &str)],
    ) -> Result<DevCrateReloadReport, DevReloadError> {
        self.load_from("native", name, files)
    }

    /// As [`Self::load`], with the crate under `parent` in the project.
    pub fn load_from(
        &self,
        parent: &str,
        name: &str,
        files: &[(&str, &str)],
    ) -> Result<DevCrateReloadReport, DevReloadError> {
        let dir = self.project.join(parent).join(name);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let manifest = dir.join("Cargo.toml");
        // The builder adds this host's own runtime features.
        let text = format!(
            "[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\ndreamvm = {{ path = {:?}, default-features = false }}\n\
             dreamvm-liveview = {{ path = {:?} }}\n",
            self.sdk_crates.join("dreamvm"),
            self.liveview,
        );
        std::fs::write(&manifest, text).unwrap();
        for (file, source) in files {
            std::fs::write(dir.join("src").join(file), source).unwrap();
        }
        let leaf = parse_leaf_manifest(&manifest).unwrap().unwrap();
        let cdylib = build_dev_leaf_cdylib(
            &leaf,
            &self.sdk_crates,
            &self.project.join("work"),
            &self.target,
        )
        .unwrap();
        self.registry.load_crate_generation(name, &cdylib)
    }
}
