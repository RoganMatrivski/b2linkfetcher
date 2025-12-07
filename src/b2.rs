#![allow(dead_code)]

use std::{rc::Rc, str::FromStr};

use anyhow::{Context, Result};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::Deserialize;
use serde_json::json;

use crate::fetcher::Client;

/// ---------------------------------------------------------------------------
/// Data types
/// ---------------------------------------------------------------------------
#[derive(Debug, Clone)]
pub struct Bucket {
    pub id: String,
    pub name: String,
    pub bucket_type: String,
}

#[derive(Debug, Clone)]
pub struct FileInfo {
    pub name: String,
    pub id: String,
    pub size: i64,
}

/// b2_authorize_account
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiAuthorizeResp {
    account_id: String,
    authorization_token: String,
    api_info: ApiInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiInfo {
    storage_api: StorageApiInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StorageApiInfo {
    api_url: String,
    download_url: String,
}

struct RawAuthInfo {
    account_id: String,
    api_url: String,
    download_url: String,
    auth_token: String,
}

pub struct B2Client {
    client: Rc<Client>,
    authinfo: RawAuthInfo,
}

impl B2Client {
    pub async fn auth(key_id: impl AsRef<str>, key_secret: impl AsRef<str>) -> Result<Self> {
        let resp: ApiAuthorizeResp = Client::new("")
            .with_basic_auth(key_id, Some(key_secret.as_ref()))
            .get_json("https://api.backblazeb2.com/b2api/v4/b2_authorize_account")
            .await?;

        let authinfo = RawAuthInfo {
            account_id: resp.account_id,
            api_url: resp.api_info.storage_api.api_url,
            download_url: resp.api_info.storage_api.download_url,
            auth_token: resp.authorization_token,
        };

        let client = Client::new(&authinfo.api_url)
            .with_authorization(&authinfo.auth_token)
            .with_cache_ttl(60 * 60);

        Ok(Self {
            client: Rc::new(client),
            authinfo,
        })
    }

    async fn api_list_buckets(&self) -> Result<Vec<ApiBucket>> {
        let res: ApiListBucketsResp = self
            .client
            .post_json(
                "/b2api/v4/b2_list_buckets",
                json!({ "accountId": self.authinfo.account_id }),
            )
            .await?;

        Ok(res.buckets)
    }

    async fn api_list_files<T: AsRef<str>>(
        &self,
        bucket_id: T,
        prefix: T,
        start: Option<T>,
    ) -> Result<ApiListFilesResp> {
        let mut body = json!({
            "bucketId": bucket_id.as_ref(),
            "prefix": prefix.as_ref(),
            "maxFileCount": 1000,
        });

        if let Some(s) = start {
            body["startFileName"] = json!(s.as_ref());
        }

        let query = serde_urlencoded::to_string(
            body.as_object()
                .expect("api_list_files isn't an object. this shouldn't have happen."),
        )
        .expect("Failed to convert body to url query param");
        let url = format!("/b2api/v4/b2_list_file_names?{query}");

        self.client
            // .post_json("/b2api/v4/b2_list_file_names", body)
            .get_json(&url)
            .await
    }

    async fn api_get_download_authorization<T: AsRef<str>>(
        &self,
        bucket_id: T,
        prefix: T,
        ttl: usize,
    ) -> Result<String> {
        let res: ApiDownloadAuthResp = self
            .client
            .post_json(
                "/b2api/v4/b2_get_download_authorization",
                json!({
                    "bucketId": bucket_id.as_ref(),
                    "fileNamePrefix": prefix.as_ref(),
                    "validDurationInSeconds": ttl
                }),
            )
            .await?;

        Ok(res.authorization_token)
    }

    async fn list_files<T: AsRef<str>>(&self, bucket_id: T, prefix: T) -> Result<Vec<FileInfo>> {
        let mut out = vec![];
        let mut next: Option<String> = None;

        loop {
            let resp = self
                .api_list_files(bucket_id.as_ref(), prefix.as_ref(), next.as_deref())
                .await?;

            let mut new_files = resp
                .files
                .into_iter()
                .filter(|x| x.action == "upload")
                .map(|f| FileInfo {
                    name: f.file_name,
                    id: f.file_id,
                    size: f.content_length,
                })
                .collect::<Vec<_>>();

            out.append(&mut new_files);

            if let Some(n) = resp.next_file_name {
                next = Some(n);
            } else {
                break;
            }
        }

        Ok(out)
    }

    pub async fn get_download_links<T: AsRef<str>>(
        &self,
        bucket_name: T,
        prefix: T,
        auth_duration: Option<usize>,
    ) -> Result<Vec<B2DownloadInfo>> {
        let bucket = self
            .api_list_buckets()
            .await?
            .into_iter()
            .find(|x| x.bucket_name == bucket_name.as_ref())
            .context("Failed to find bucket")?;
        let bucket_id = &bucket.bucket_id.as_str();
        let files = self.list_files(bucket_id, &prefix.as_ref()).await?;
        let dl_auth = self
            .api_get_download_authorization(
                bucket_id,
                &prefix.as_ref(),
                auth_duration.unwrap_or(60 * 60 * 24 * 2),
            )
            .await?;

        files
            .into_iter()
            .map(|f| {
                let encoded = utf8_percent_encode(&f.name, NON_ALPHANUMERIC).to_string();
                let url = format!(
                    "{}/file/{}/{}",
                    self.authinfo.download_url, bucket.bucket_name, encoded
                );
                let url = format!("{url}?Authorization={dl_auth}");
                let path = std::path::PathBuf::from_str(&f.name)?;

                Ok(B2DownloadInfo {
                    url,
                    path,
                    size: f.size as usize,
                })
            })
            .collect::<Result<Vec<_>>>()
    }
}
/// b2_list_buckets
#[derive(Deserialize)]
struct ApiListBucketsResp {
    buckets: Vec<ApiBucket>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiBucket {
    bucket_id: String,
    bucket_name: String,
    bucket_type: String,
}

/// b2_list_file_names
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiListFilesResp {
    files: Vec<ApiFile>,
    next_file_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiFile {
    file_name: String,
    file_id: String,
    action: String,
    content_length: i64,
}

/// b2_get_download_authorization
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiDownloadAuthResp {
    authorization_token: String,
}

#[derive(Debug)]
pub struct B2DownloadInfo {
    pub url: String,
    pub path: std::path::PathBuf,
    pub size: usize,
}
