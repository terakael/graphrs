use anyhow::Result;
use reqwest::Client;
use serde::{de::DeserializeOwned, Serialize};
use std::collections::HashMap;

const BASE_URL: &str = "https://graph.microsoft.com/v1.0";

pub struct GraphClient {
    http: Client,
    access_token: String,
}

impl GraphClient {
    pub fn new(access_token: impl Into<String>) -> Self {
        Self {
            http: Client::new(),
            access_token: access_token.into(),
        }
    }

    /// GET an arbitrary URL, returning raw bytes (for downloading external images).
    pub async fn get_bytes(&self, url: &str) -> Result<bytes::Bytes> {
        let bytes = self
            .http
            .get(url)
            .bearer_auth(&self.access_token)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        Ok(bytes)
    }

    /// POST {BASE_URL}{path} with a JSON body, returning deserialized response.
    pub async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T> {
        let url = format!("{BASE_URL}{path}");
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&self.access_token)
            .json(body)
            .send()
            .await?
            .error_for_status()?
            .json::<T>()
            .await?;
        Ok(resp)
    }

    /// GET {BASE_URL}{path} with optional query params.
    pub async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        params: &HashMap<&str, &str>,
    ) -> Result<T> {
        let url = format!("{BASE_URL}{path}");
        let resp = self
            .http
            .get(&url)
            .bearer_auth(&self.access_token)
            .query(&params.iter().collect::<Vec<_>>())
            .send()
            .await?
            .error_for_status()?
            .json::<T>()
            .await?;
        Ok(resp)
    }
}
