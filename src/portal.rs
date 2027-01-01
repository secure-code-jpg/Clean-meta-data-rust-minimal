// SPDX-License-Identifier: GPL-3.0-only
//! In-app selections use FileChooser. Flatpak forwards desktop selections separately.
use ashpd::desktop::file_chooser::SelectedFiles;
use futures_lite::future::block_on;
use std::path::PathBuf;

pub enum Picker {
    Files,
    Folder,
    Destination,
    Save(String),
}

impl Picker {
    async fn request(&self) -> Result<SelectedFiles, ashpd::Error> {
        match self {
            Self::Save(name) => SelectedFiles::save_file()
                .title("Save a clean copy under a new name")
                .current_name(name.as_str())
                .send()
                .await?
                .response(),
            other => {
                let title = match other {
                    Self::Files => "Choose files to inspect",
                    Self::Folder => "Choose a folder including subfolders",
                    _ => "Choose a folder for clean copies",
                };
                SelectedFiles::open_file()
                    .title(title)
                    .directory(!matches!(other, Self::Files))
                    .multiple(matches!(other, Self::Files))
                    .send()
                    .await?
                    .response()
            }
        }
    }

    /// Called on the worker. A cancelled request never supplies a path.
    pub fn choose(&self) -> Result<Vec<PathBuf>, String> {
        let selection = match block_on(self.request()) {
            Ok(selection) => selection,
            Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => {
                return Ok(Vec::new());
            }
            Err(_) => return Err("File portal failed. Check the desktop portal backend.".into()),
        };
        let uris = selection.uris();
        if !matches!(self, Self::Files) && uris.len() > 1 {
            return Err("Unexpected selection from the portal.".into());
        }
        uris.iter()
            .map(|uri| {
                let uri = url::Url::parse(uri.as_str())
                    .map_err(|_| "Invalid URI provided by the portal.")?;
                if uri.scheme() == "file" && uri.query().is_none() && uri.fragment().is_none() {
                    if let Ok(path) = uri.to_file_path() {
                        if path.is_absolute() {
                            return Ok(path);
                        }
                    }
                }
                Err("Only local files provided by the portal are supported.".into())
            })
            .collect()
    }
}
