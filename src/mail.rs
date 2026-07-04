use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use htmd::HtmlToMarkdown;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::OnceLock;

use crate::client::GraphClient;

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailAddress {
    pub name: Option<String>,
    pub address: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recipient {
    #[serde(rename = "emailAddress")]
    pub email_address: EmailAddress,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Body {
    #[serde(rename = "contentType")]
    pub content_type: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub subject: Option<String>,
    pub from: Option<Recipient>,
    #[serde(rename = "receivedDateTime")]
    pub received_date_time: Option<String>,
    #[serde(rename = "isRead")]
    pub is_read: Option<bool>,
    #[serde(rename = "hasAttachments")]
    pub has_attachments: Option<bool>,
    #[serde(rename = "bodyPreview")]
    pub body_preview: Option<String>,
    #[serde(rename = "toRecipients")]
    pub to_recipients: Option<Vec<Recipient>>,
    #[serde(rename = "ccRecipients")]
    pub cc_recipients: Option<Vec<Recipient>>,
    pub body: Option<Body>,
    pub attachments: Option<Vec<Attachment>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attachment {
    #[serde(rename = "@odata.type")]
    pub odata_type: String,
    pub id: String,
    pub name: String,
    pub size: Option<u64>,
    #[serde(rename = "contentType")]
    pub content_type: Option<String>,
    #[serde(rename = "isInline")]
    pub is_inline: Option<bool>,
    #[serde(rename = "contentId")]
    pub content_id: Option<String>,
    // fileAttachment
    #[serde(rename = "contentBytes")]
    pub content_bytes: Option<String>,
    // itemAttachment — nested message
    pub item: Option<Box<Message>>,
}

#[derive(Deserialize)]
struct ListResponse {
    value: Vec<Message>,
}

// ---------------------------------------------------------------------------
// Output types returned to the CLI
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct AttachmentOut {
    pub name: String,
    pub path: String,
    pub content_type: String,
}

#[derive(Debug, Serialize)]
pub struct GetOut {
    pub id: String,
    pub dir: String,
    pub markdown: String,
    pub attachments: Vec<AttachmentOut>,
}

// ---------------------------------------------------------------------------
// API
// ---------------------------------------------------------------------------

const LIST_SELECT: &str = "id,subject,from,receivedDateTime,isRead,hasAttachments,bodyPreview";

pub async fn list_messages(
    client: &GraphClient,
    folder: &str,
    top: u32,
    unread_only: bool,
) -> Result<Vec<Message>> {
    let path = format!("/me/mailFolders/{folder}/messages");
    let top_str = top.to_string();
    let mut params = HashMap::new();
    params.insert("$select", LIST_SELECT);
    params.insert("$top", top_str.as_str());
    params.insert("$orderby", "receivedDateTime desc");
    if unread_only {
        params.insert("$filter", "isRead eq false");
    }
    let resp: ListResponse = client.get(&path, &params).await?;
    Ok(resp.value)
}

pub async fn search_messages(client: &GraphClient, query: &str, top: u32) -> Result<Vec<Message>> {
    let top_str = top.to_string();
    let query_str = format!("\"{query}\"");
    let mut params = HashMap::new();
    params.insert("$select", LIST_SELECT);
    params.insert("$search", query_str.as_str());
    params.insert("$top", top_str.as_str());
    let resp: ListResponse = client.get("/me/messages", &params).await?;
    Ok(resp.value)
}

pub async fn get_message(client: &GraphClient, message_id: &str) -> Result<GetOut> {
    let path = format!("/me/messages/{message_id}");
    let mut params = HashMap::new();
    params.insert(
        "$select",
        "id,subject,from,toRecipients,ccRecipients,receivedDateTime,body",
    );
    params.insert("$expand", "attachments");
    let msg: Message = client.get(&path, &params).await?;

    let hash = id_hash(&msg.id);
    let dir = PathBuf::from(format!("/tmp/mail/{hash}"));
    std::fs::create_dir_all(&dir)?;

    let attachments_dir = dir.join("attachments");

    let mut att_out: Vec<AttachmentOut> = Vec::new();
    let atts = msg.attachments.as_deref().unwrap_or(&[]);

    // Build cid -> local filename map for inline image rewriting
    let cid_map = build_cid_map(atts, &attachments_dir);

    // Write all attachments, collecting output entries
    if !atts.is_empty() {
        std::fs::create_dir_all(&attachments_dir)?;
        for att in atts {
            write_attachment(client, att, &attachments_dir, &mut att_out).await?;
        }
    }

    // Convert body to markdown with cid rewrites and external image downloads
    let html = msg
        .body
        .as_ref()
        .map(|b| b.content.as_str())
        .unwrap_or("");
    let content_type = msg
        .body
        .as_ref()
        .map(|b| b.content_type.as_str())
        .unwrap_or("html");

    let markdown = if content_type == "html" {
        let rewritten = rewrite_cids(html, &cid_map);
        let (md, ext_atts) = download_external_images(client, &rewritten, &attachments_dir).await?;
        att_out.extend(ext_atts);
        md
    } else {
        html.to_owned()
    };

    let subject = msg.subject.as_deref().unwrap_or("(no subject)");
    let md_path = dir.join("body.md");
    std::fs::write(&md_path, format!("# {subject}\n\n{markdown}"))?;

    Ok(GetOut {
        id: msg.id.clone(),
        dir: dir.to_string_lossy().into_owned(),
        markdown: md_path.to_string_lossy().into_owned(),
        attachments: att_out,
    })
}

// ---------------------------------------------------------------------------
// Attachment writing (recursive for itemAttachment)
// ---------------------------------------------------------------------------

fn build_cid_map(atts: &[Attachment], attachments_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for att in atts {
        if let Some(cid) = &att.content_id {
            let local = attachments_dir.join(&att.name);
            map.insert(cid.clone(), local.to_string_lossy().into_owned());
        }
    }
    map
}

fn write_attachment<'a>(
    client: &'a GraphClient,
    att: &'a Attachment,
    dir: &'a Path,
    out: &'a mut Vec<AttachmentOut>,
) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
    Box::pin(async move {
        if att.odata_type.contains("fileAttachment") {
            if let Some(b64) = &att.content_bytes {
                let bytes = B64.decode(b64.as_bytes())?;
                let path = dir.join(&att.name);
                std::fs::write(&path, &bytes)?;
                out.push(AttachmentOut {
                    name: att.name.clone(),
                    path: path.to_string_lossy().into_owned(),
                    content_type: att.content_type.clone().unwrap_or_default(),
                });
            }
        } else if att.odata_type.contains("itemAttachment") {
            if let Some(item) = &att.item {
                write_item_attachment(client, item, dir, out).await?;
            }
        }
        Ok(())
    })
}

fn write_item_attachment<'a>(
    client: &'a GraphClient,
    msg: &'a Message,
    dir: &'a Path,
    out: &'a mut Vec<AttachmentOut>,
) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
    Box::pin(async move {
    let subject_slug = slugify(msg.subject.as_deref().unwrap_or("attachment"));
    let nested_atts = msg.attachments.as_deref().unwrap_or(&[]);

    // Resolve nested attachments dir (only create if needed)
    let nested_dir = dir.join(&subject_slug);
    let nested_atts_dir = nested_dir.join("attachments");
    let cid_map = build_cid_map(nested_atts, &nested_atts_dir);

    if !nested_atts.is_empty() {
        std::fs::create_dir_all(&nested_atts_dir)?;
        let mut nested_out: Vec<AttachmentOut> = Vec::new();
        for att in nested_atts {
            write_attachment(client, att, &nested_atts_dir, &mut nested_out).await?;
        }
        // Report nested attachments relative to the parent
        for a in nested_out {
            out.push(a);
        }
    }

    let html = msg.body.as_ref().map(|b| b.content.as_str()).unwrap_or("");
    let content_type = msg.body.as_ref().map(|b| b.content_type.as_str()).unwrap_or("html");

    let markdown = if content_type == "html" {
        let rewritten = rewrite_cids(html, &cid_map);
        let (md, ext_atts) = download_external_images(client, &rewritten, &nested_atts_dir).await?;
        out.extend(ext_atts);
        md
    } else {
        html.to_owned()
    };

    let subject = msg.subject.as_deref().unwrap_or("(no subject)");
    let md_filename = format!("{subject_slug}.md");
    let md_path = dir.join(&md_filename);
    std::fs::write(&md_path, format!("# {subject}\n\n{markdown}"))?;

    out.push(AttachmentOut {
        name: md_filename,
        path: md_path.to_string_lossy().into_owned(),
        content_type: "message/rfc822".to_owned(),
    });

    Ok(())
    })
}

// ---------------------------------------------------------------------------
// HTML helpers
// ---------------------------------------------------------------------------

fn rewrite_cids(html: &str, cid_map: &HashMap<String, String>) -> String {
    let mut result = html.to_owned();
    for (cid, local_path) in cid_map {
        result = result.replace(
            &format!("src=\"cid:{cid}\""),
            &format!("src=\"{local_path}\""),
        );
    }
    result
}

async fn download_external_images(
    client: &GraphClient,
    html: &str,
    dir: &Path,
) -> Result<(String, Vec<AttachmentOut>)> {
    static IMG_RE: OnceLock<Regex> = OnceLock::new();
    let re = IMG_RE.get_or_init(|| Regex::new(r#"src="(https?://[^"]+)""#).unwrap());

    let srcs: Vec<String> = re
        .captures_iter(html)
        .map(|c| c[1].to_owned())
        .collect();

    let mut rewrites: Vec<(String, String)> = Vec::new();
    let mut att_out: Vec<AttachmentOut> = Vec::new();

    for src in srcs {
        let filename = src
            .split('?').next().unwrap_or(&src)
            .rsplit('/').next().unwrap_or("image")
            .to_owned();
        // Avoid duplicate filenames by hashing URL if filename is too generic
        let filename = if filename.is_empty() || filename == "image" {
            format!("{}.bin", &id_hash(&src)[..8])
        } else {
            filename
        };

        if !dir.exists() {
            std::fs::create_dir_all(dir)?;
        }
        let path = dir.join(&filename);

        match client.get_bytes(&src).await {
            Ok(bytes) => {
                std::fs::write(&path, &bytes)?;
                att_out.push(AttachmentOut {
                    name: filename.clone(),
                    path: path.to_string_lossy().into_owned(),
                    content_type: "image/*".to_owned(),
                });
                rewrites.push((src, path.to_string_lossy().into_owned()));
            }
            Err(e) => {
                eprintln!("warning: could not download image {src}: {e}");
            }
        }
    }

    let mut result = html.to_owned();
    for (original, local) in &rewrites {
        result = result.replace(
            &format!("src=\"{original}\""),
            &format!("src=\"{local}\""),
        );
    }

    let markdown = HtmlToMarkdown::builder()
        .skip_tags(vec!["script", "style"])
        .build()
        .convert(&result)
        .unwrap_or_else(|_| result);

    Ok((markdown, att_out))
}

// ---------------------------------------------------------------------------
// Utilities
// ---------------------------------------------------------------------------

pub fn id_hash(id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(id.as_bytes());
    format!("{:x}", hasher.finalize())[..16].to_owned()
}

fn slugify(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() || c == '-' { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}
