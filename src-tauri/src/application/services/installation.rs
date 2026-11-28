use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::{
    application::utils::event::Event,
    domain::models::version::{Flavor, Variant, Version},
};

#[derive(Clone)]
pub struct InstallationService {
    inner: Arc<InstallationServiceInner>,
}

struct InstallationServiceInner {
    remove_event: Event<InstallationRemoveEventArgs>,
    dir: PathBuf,
}

impl InstallationService {
    pub fn new(dir: &Path) -> Self {
        Self {
            inner: Arc::new(InstallationServiceInner {
                remove_event: Event::new(),
                dir: dir.to_owned(),
            }),
        }
    }

    pub fn remove_event(&self) -> &Event<InstallationRemoveEventArgs> {
        &self.inner.remove_event
    }

    pub fn create(
        &self,
        id: &str,
        name: &str,
        version: Version,
        flavor: Flavor,
        variant: Variant,
        platform: &str,
    ) -> InstallationTransaction {
        InstallationTransaction {
            dir: self.inner.dir.join(id),
            id: id.to_owned(),
            name: name.to_owned(),
            version,
            flavor,
            variant,
            platform: platform.to_owned(),
        }
    }

    pub async fn list(&self) -> Result<Vec<Installation>> {
        let mut installations = Vec::<Installation>::new();

        let mut entries = match tokio::fs::read_dir(&self.inner.dir).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(installations),
            entries => entries?,
        };

        while let Some(entry) = entries.next_entry().await? {
            let file_type = entry.file_type().await?;
            if !file_type.is_dir() {
                continue;
            }

            let id = match entry.file_name().into_string() {
                Ok(id) => id,
                Err(_) => continue,
            };

            let dir = entry.path();
            let metadata = match InstallationMetadata::load(&dir).await {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };

            let installation = Installation {
                dir,
                id,
                name: metadata.name,
                version: metadata.version.parse()?,
                flavor: metadata.flavor.parse()?,
                variant: if metadata.mono {
                    Variant::Mono
                } else {
                    Variant::Standard
                },
                platform: metadata.platform,
                executable: metadata.executable.into(),
            };

            installations.push(installation);
        }

        Ok(installations)
    }

    pub async fn get(&self, id: &str) -> Result<InstallationHandle> {
        let dir = self.inner.dir.join(id);
        let metadata = InstallationMetadata::load(&dir).await?;
        let installation = InstallationHandle::new(&dir, id, &metadata.executable);

        installation
            .remove_event()
            .subscribe(self.inner.remove_event.clone());

        Ok(installation)
    }
}

pub struct Installation {
    pub dir: PathBuf,
    pub id: String,
    pub name: String,
    pub version: Version,
    pub flavor: Flavor,
    pub variant: Variant,
    pub platform: String,
    pub executable: PathBuf,
}

pub struct InstallationHandle {
    remove_event: Event<InstallationRemoveEventArgs>,
    dir: PathBuf,
    id: String,
    executable: String,
}

impl InstallationHandle {
    pub fn new(dir: &Path, id: &str, executable: &str) -> Self {
        Self {
            remove_event: Event::new(),
            dir: dir.to_owned(),
            id: id.to_owned(),
            executable: executable.to_owned(),
        }
    }

    pub fn remove_event(&self) -> &Event<InstallationRemoveEventArgs> {
        &self.remove_event
    }

    pub fn launch(&self) -> Result<()> {
        let executable = self.dir.join(&self.executable);
        Command::new(executable).spawn()?;
        Ok(())
    }

    pub async fn uninstall(&self) -> Result<()> {
        tokio::fs::remove_dir_all(&self.dir).await?;

        let args = InstallationRemoveEventArgs::new(&self.id);
        self.remove_event.invoke(Arc::new(args));

        Ok(())
    }

    pub async fn reveal(&self) -> Result<()> {
        let executable = self.dir.join(&self.executable);
        
        tokio::task::spawn_blocking(|| -> Result<()> {
            opener::reveal(executable)?;
            Ok(())
        }).await??;

        Ok(())
    }
}

pub struct InstallationTransaction {
    dir: PathBuf,
    id: String,
    name: String,
    version: Version,
    flavor: Flavor,
    variant: Variant,
    platform: String,
}

impl InstallationTransaction {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub async fn commit(self, executable: &Path) -> Result<Installation> {
        let installation = Installation {
            dir: self.dir,
            id: self.id,
            name: self.name,
            version: self.version,
            flavor: self.flavor,
            variant: self.variant,
            platform: self.platform,
            executable: executable.to_owned(),
        };

        let metadata = InstallationMetadata {
            name: installation.name.clone(),
            version: installation.version.to_string(),
            flavor: installation.flavor.to_string(),
            mono: match installation.variant {
                Variant::Standard => false,
                Variant::Mono => true,
            },
            platform: installation.platform.clone(),
            executable: installation
                .executable
                .clone()
                .into_os_string()
                .into_string()
                .unwrap(),
        };

        metadata.save(&installation.dir).await?;

        Ok(installation)
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct InstallationMetadata {
    pub name: String,
    pub version: String,
    pub flavor: String,
    #[serde(default)]
    pub mono: bool,
    pub platform: String,
    pub executable: String,
}

impl InstallationMetadata {
    async fn save(&self, dir: &Path) -> Result<()> {
        let bytes = serde_json::to_vec(self)?;
        let path = dir.join("metadata.hub.json");
        tokio::fs::write(path, bytes).await?;
        Ok(())
    }

    async fn load(dir: &Path) -> Result<InstallationMetadata> {
        let path = dir.join("metadata.hub.json");
        let bytes = tokio::fs::read(path).await?;
        let metadata = serde_json::from_slice::<InstallationMetadata>(&bytes)?;
        Ok(metadata)
    }
}

pub struct InstallationRemoveEventArgs {
    pub id: String,
}

impl InstallationRemoveEventArgs {
    pub fn new(id: &str) -> Self {
        Self { id: id.to_owned() }
    }
}
