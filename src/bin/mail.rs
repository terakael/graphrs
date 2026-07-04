use anyhow::Result;
use clap::{Parser, Subcommand};
use graphrs::{auth, client::GraphClient, mail};
use serde::Serialize;

#[derive(Parser)]
#[command(name = "mail", about = "Microsoft 365 mail CLI")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List messages in a folder (default: inbox).
    List {
        /// Folder name or ID (inbox, sent, drafts, or a folder ID).
        #[arg(long, default_value = "inbox")]
        folder: String,
        /// Maximum number of messages to return.
        #[arg(long, default_value_t = 20)]
        top: u32,
        /// Return only unread messages.
        #[arg(long)]
        unread: bool,
    },
    /// Search messages across all folders (KQL query).
    Search {
        /// KQL query string (e.g. "from:alice subject:invoice").
        query: String,
        /// Maximum number of messages to return.
        #[arg(long, default_value_t = 20)]
        top: u32,
    },
    /// Fetch a message and write it to /tmp/mail/<hash>/.
    Get {
        /// Message ID.
        id: String,
    },
    /// Authenticate via device code flow and cache the token.
    Login,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.cmd {
        Cmd::Login => {
            auth::login().await?;
        }

        Cmd::List { folder, top, unread } => {
            let token = auth::get_access_token().await?;
            let client = GraphClient::new(token);
            let msgs = mail::list_messages(&client, &folder, top, unread).await?;
            let out: Vec<MessageOut> = msgs.iter().map(MessageOut::from_list).collect();
            println!("{}", serde_json::to_string_pretty(&out)?);
        }

        Cmd::Search { query, top } => {
            let token = auth::get_access_token().await?;
            let client = GraphClient::new(token);
            let msgs = mail::search_messages(&client, &query, top).await?;
            let out: Vec<MessageOut> = msgs.iter().map(MessageOut::from_list).collect();
            println!("{}", serde_json::to_string_pretty(&out)?);
        }

        Cmd::Get { id } => {
            let token = auth::get_access_token().await?;
            let client = GraphClient::new(token);
            let result = mail::get_message(&client, &id).await?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
    }

    Ok(())
}

#[derive(Serialize)]
struct MessageOut<'a> {
    id: &'a str,
    subject: Option<&'a str>,
    from: Option<FromOut<'a>>,
    received: Option<&'a str>,
    is_read: Option<bool>,
    has_attachments: Option<bool>,
    body_preview: Option<&'a str>,
}

#[derive(Serialize)]
struct FromOut<'a> {
    name: Option<&'a str>,
    address: Option<&'a str>,
}

impl<'a> MessageOut<'a> {
    fn from_list(m: &'a mail::Message) -> Self {
        let from = m.from.as_ref().map(|r| FromOut {
            name: r.email_address.name.as_deref(),
            address: r.email_address.address.as_deref(),
        });
        Self {
            id: &m.id,
            subject: m.subject.as_deref(),
            from,
            received: m.received_date_time.as_deref(),
            is_read: m.is_read,
            has_attachments: m.has_attachments,
            body_preview: m.body_preview.as_deref(),
        }
    }
}
