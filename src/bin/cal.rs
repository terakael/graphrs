use anyhow::Result;
use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use clap::{Parser, Subcommand};
use graphrs::{auth, calendar::{self, CreateAttendee, CreateEventBody, EmailAddress, Event, EventBody, EventDateTime}, client::GraphClient};
use serde::Serialize;

#[derive(Parser)]
#[command(name = "cal", about = "Microsoft 365 calendar CLI")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List events in a date range (defaults to today).
    List {
        /// Start date (YYYY-MM-DD). Defaults to today.
        #[arg(long)]
        start: Option<String>,
        /// End date (YYYY-MM-DD, inclusive). Defaults to start.
        #[arg(long)]
        end: Option<String>,
    },
    /// Get a single event by ID.
    Get {
        /// Event ID.
        id: String,
    },
    /// Create a new calendar event.
    Create {
        /// Event subject/title.
        #[arg(long)]
        subject: String,
        /// Start datetime (YYYY-MM-DDTHH:MM, local time).
        #[arg(long)]
        start: String,
        /// Duration in minutes (must be positive).
        #[arg(long, default_value = "60")]
        duration: i64,
        /// Inline body text (alternative to --body-file).
        #[arg(long, conflicts_with = "body_file")]
        body: Option<String>,
        /// Path to a file whose contents become the event body, alternative to --body (.html/.htm → HTML, other → plain text).
        #[arg(long, conflicts_with = "body")]
        body_file: Option<String>,
        /// Location string (e.g. a Zoom URL).
        #[arg(long)]
        location: Option<String>,
        /// Attendee emails, comma-separated.
        #[arg(long)]
        attendees: Option<String>,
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

        Cmd::List { start, end } => {
            let token = auth::get_access_token().await?;
            let client = GraphClient::new(token);

            let today = Local::now().date_naive();
            let start_date = parse_date(start.as_deref(), today)?;
            let end_date = parse_date(end.as_deref(), start_date)?;

            let start_dt: DateTime<Utc> = Local
                .from_local_datetime(&start_date.and_hms_opt(0, 0, 0).unwrap())
                .unwrap()
                .with_timezone(&Utc);
            let end_dt: DateTime<Utc> = Local
                .from_local_datetime(&end_date.and_hms_opt(23, 59, 59).unwrap())
                .unwrap()
                .with_timezone(&Utc);

            let events = calendar::list_events(&client, start_dt, end_dt).await?;
            let out: Vec<EventOut> = events.iter().map(EventOut::from).collect();
            println!("{}", serde_json::to_string_pretty(&out)?);
        }

        Cmd::Create { subject, start, duration, body, body_file, location, attendees } => {
            let token = auth::get_access_token().await?;
            let client = GraphClient::new(token);

            if duration <= 0 {
                anyhow::bail!("--duration must be a positive number of minutes");
            }

            let naive = NaiveDateTime::parse_from_str(&start, "%Y-%m-%dT%H:%M")
                .map_err(|_| anyhow::anyhow!("invalid start '{start}', expected YYYY-MM-DDTHH:MM"))?;
            let start_utc = Local::now()
                .timezone()
                .from_local_datetime(&naive)
                .single()
                .ok_or_else(|| anyhow::anyhow!("ambiguous or nonexistent local time '{start}' (DST transition) — use a different time"))?
                .with_timezone(&Utc);
            let end_utc = start_utc + Duration::minutes(duration);

            let attendee_list: Option<Vec<CreateAttendee>> = attendees.map(|s| {
                s.split(',')
                    .map(|e| e.trim().to_string())
                    .filter(|e| !e.is_empty())
                    .map(|email| CreateAttendee {
                        email_address: EmailAddress { name: None, address: Some(email) },
                        attendee_type: "required".to_string(),
                    })
                    .collect()
            });

            let body = CreateEventBody {
                subject,
                start: EventDateTime {
                    date_time: start_utc.format("%Y-%m-%dT%H:%M:%S").to_string(),
                    time_zone: "UTC".to_string(),
                },
                end: EventDateTime {
                    date_time: end_utc.format("%Y-%m-%dT%H:%M:%S").to_string(),
                    time_zone: "UTC".to_string(),
                },
                body: resolve_body(body, body_file)?,
                location: location.map(|l| calendar::Location { display_name: Some(l) }),
                attendees: attendee_list,
            };

            let event = calendar::create_event(&client, &body).await?;
            println!("{}", serde_json::to_string_pretty(&EventOut::from(&event))?);
        }

        Cmd::Get { id } => {
            let token = auth::get_access_token().await?;
            let client = GraphClient::new(token);
            let event = calendar::get_event(&client, &id).await?;
            println!("{}", serde_json::to_string_pretty(&EventOut::from(&event))?);
        }
    }

    Ok(())
}

#[derive(Serialize)]
struct EventOut<'a> {
    id: &'a str,
    subject: Option<&'a str>,
    start: Option<&'a calendar::EventDateTime>,
    end: Option<&'a calendar::EventDateTime>,
    organizer: Option<&'a calendar::Organizer>,
    join_url: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attendees: Option<&'a Vec<calendar::Attendee>>,
}

impl<'a> From<&'a Event> for EventOut<'a> {
    fn from(e: &'a Event) -> Self {
        Self {
            id: &e.id,
            subject: e.subject.as_deref(),
            start: e.start.as_ref(),
            end: e.end.as_ref(),
            organizer: e.organizer.as_ref(),
            join_url: e.join_url(),
            attendees: e.attendees.as_ref(),
        }
    }
}

fn resolve_body(body: Option<String>, body_file: Option<String>) -> Result<Option<EventBody>> {
    if let Some(content) = body {
        return Ok(Some(EventBody { content_type: "text".to_string(), content }));
    }
    if let Some(path) = body_file {
        let content = std::fs::read_to_string(&path)
            .map_err(|e| anyhow::anyhow!("failed to read --body-file '{path}': {e}"))?;
        let content_type = match std::path::Path::new(&path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("html") | Some("htm") => "html",
            _ => "text",
        }.to_string();
        return Ok(Some(EventBody { content_type, content }));
    }
    Ok(None)
}

fn parse_date(s: Option<&str>, default: chrono::NaiveDate) -> Result<chrono::NaiveDate> {
    match s {
        None => Ok(default),
        Some(s) => NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .map_err(|_| anyhow::anyhow!("invalid date '{s}', expected YYYY-MM-DD")),
    }
}

