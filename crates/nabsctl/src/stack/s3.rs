//! An S3 store of the operator for documents and article images (`nabsctl init --s3 FILE`)
//! instead of the built-in Garage; `compose.s3.yaml` hands it to the services.

use std::path::Path;

use serde::Deserialize;

use super::{StackError, env_value, read_private};

/// Names the store in compose.env; without it the installation uses the built-in one.
pub(super) const ENDPOINT: &str = "NABS_S3_ENDPOINT";
const REGION: &str = "NABS_S3_REGION";
const DOCUMENTS: &str = "NABS_S3_DOCUMENTS_BUCKET";
const IMAGES: &str = "NABS_S3_IMAGES_BUCKET";

/// The content of FILE. The buckets exist already and differ; the key may read, write and
/// delete objects in both.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalS3 {
    endpoint: String,
    region: String,
    documents_bucket: String,
    images_bucket: String,
    pub(super) access_key_id: String,
    pub(super) secret_access_key: String,
}

impl ExternalS3 {
    pub fn read(path: &Path) -> Result<Self, StackError> {
        let refuse = |why: &str| StackError::Refused(format!("S3 file {}: {why}", path.display()));
        let data = match read_private(path, 4096) {
            Ok(Some(data)) => data,
            Ok(None) => return Err(refuse("does not exist")),
            Err(StackError::UnsafeState) => {
                return Err(refuse(
                    "must be a file of at most 4 KiB that only you can read (chmod 600)",
                ));
            }
            Err(error) => return Err(error),
        };
        // The parser's own message could repeat a part of the secret.
        let s3: Self = serde_json::from_slice(&data).map_err(|_| {
            refuse(
                "must be JSON with endpoint, region, documents_bucket, images_bucket, \
                 access_key_id and secret_access_key",
            )
        })?;
        s3.check().map_err(refuse)?;
        Ok(s3)
    }

    /// The rules of the services, so that a mistake shows here and not as a service that does
    /// not start; none of the values needs quotes in compose.env.
    fn check(&self) -> Result<(), &'static str> {
        let only = |text: &str, extra: &[u8]| {
            !text.is_empty()
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || extra.contains(&byte))
        };
        let origin = self
            .endpoint
            .strip_prefix("https://")
            .or_else(|| self.endpoint.strip_prefix("http://"));
        if !origin.is_some_and(|origin| only(origin, b"-.:")) {
            return Err(
                "endpoint must be an address without a path, such as https://s3.example.com",
            );
        }
        if !only(&self.region, b"-") {
            return Err("region must be a name such as eu-central-1");
        }
        for bucket in [&self.documents_bucket, &self.images_bucket] {
            if !(3..=63).contains(&bucket.len())
                || !only(bucket, b"-.")
                || bucket.bytes().any(|byte| byte.is_ascii_uppercase())
            {
                return Err(
                    "a bucket name has 3 to 63 lower-case letters, digits, dots or hyphens",
                );
            }
        }
        if self.documents_bucket == self.images_bucket {
            return Err("documents_bucket and images_bucket must differ");
        }
        if !only(&self.access_key_id, b"-_.") {
            return Err("access_key_id must be letters, digits, dots, hyphens or underscores");
        }
        if self.secret_access_key.trim().is_empty() {
            return Err("secret_access_key is empty");
        }
        Ok(())
    }

    pub(super) fn settings(&self) -> [(&'static str, &str); 4] {
        [
            (ENDPOINT, &self.endpoint),
            (REGION, &self.region),
            (DOCUMENTS, &self.documents_bucket),
            (IMAGES, &self.images_bucket),
        ]
    }

    /// Whether `env` (compose.env) already names this store.
    pub(super) fn chosen(&self, env: &str) -> bool {
        self.settings()
            .iter()
            .all(|(name, value)| env_value(env, name) == Some(*value))
    }
}
