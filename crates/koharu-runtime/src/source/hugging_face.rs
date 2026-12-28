use std::path::PathBuf;

use anyhow::Context;
use reqwest::Url;

use crate::{Store, download};

const ENDPOINT: &str = "https://huggingface.co";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum RepositoryKind {
    Model,
    Dataset,
}

/// An immutable file snapshot hosted by Hugging Face.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct HuggingFaceFile<'a> {
    kind: RepositoryKind,
    repository: &'a str,
    revision: &'a str,
    filename: &'a str,
}

impl<'a> HuggingFaceFile<'a> {
    #[must_use]
    pub const fn pinned(repository: &'a str, revision: &'a str, filename: &'a str) -> Self {
        Self {
            kind: RepositoryKind::Model,
            repository,
            revision,
            filename,
        }
    }

    #[must_use]
    pub const fn pinned_dataset(repository: &'a str, revision: &'a str, filename: &'a str) -> Self {
        Self {
            kind: RepositoryKind::Dataset,
            ..Self::pinned(repository, revision, filename)
        }
    }

    #[must_use]
    pub fn exists(self) -> bool {
        self.path().is_file()
    }

    #[tracing::instrument(skip_all)]
    pub async fn resolve(self) -> anyhow::Result<PathBuf> {
        let url = self.url()?;
        Store::file(self.path(), move |stage| async move {
            download::fetch_as(self.filename, url.as_str(), &stage).await
        })
        .await
    }

    /// The file's plain address. Hugging Face's own client hands a file over in finished pieces of
    /// up to 64 MB, so its progress stands still and then jumps; this way is as fast.
    fn url(self) -> anyhow::Result<Url> {
        let mut url = Url::parse(ENDPOINT)?;
        {
            let mut path = url
                .path_segments_mut()
                .ok()
                .context("Hugging Face's address takes no path")?;
            if self.kind == RepositoryKind::Dataset {
                path.push("datasets");
            }
            path.extend(self.repository.split('/'))
                .extend(["resolve", self.revision])
                .extend(self.filename.split('/'));
        }
        Ok(url)
    }

    fn path(self) -> PathBuf {
        Store::root()
            .join("hugging-face")
            .join(match self.kind {
                RepositoryKind::Model => "models",
                RepositoryKind::Dataset => "datasets",
            })
            .join(self.repository.replace(['/', '\\'], "--"))
            .join("snapshots")
            .join(self.revision)
            .join(self.filename)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_has_its_plain_address() {
        assert_eq!(
            HuggingFaceFile::pinned("owner/name", "abc", "vae/model.safetensors")
                .url()
                .unwrap()
                .as_str(),
            "https://huggingface.co/owner/name/resolve/abc/vae/model.safetensors"
        );
        assert_eq!(
            HuggingFaceFile::pinned_dataset("owner/fonts", "abc", "Some Font #1.ttf")
                .url()
                .unwrap()
                .as_str(),
            "https://huggingface.co/datasets/owner/fonts/resolve/abc/Some%20Font%20%231.ttf"
        );
    }
}
