use anyhow::Result;
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

use crate::client::GraphClient;

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventDateTime {
    #[serde(rename = "dateTime")]
    pub date_time: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailAddress {
    pub name: Option<String>,
    pub address: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Organizer {
    #[serde(rename = "emailAddress")]
    pub email_address: EmailAddress,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Location {
    #[serde(rename = "displayName")]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attendee {
    #[serde(rename = "emailAddress")]
    pub email_address: EmailAddress,
    #[serde(rename = "type")]
    pub attendee_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlineMeeting {
    #[serde(rename = "joinUrl")]
    pub join_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub subject: Option<String>,
    pub start: Option<EventDateTime>,
    pub end: Option<EventDateTime>,
    pub organizer: Option<Organizer>,
    pub location: Option<Location>,
    #[serde(rename = "onlineMeeting")]
    pub online_meeting: Option<OnlineMeeting>,
    #[serde(rename = "webLink")]
    pub web_link: Option<String>,
    pub attendees: Option<Vec<Attendee>>,
}

impl Event {
    /// Returns the best available join URL for the meeting:
    /// 1. `onlineMeeting.joinUrl` (Teams)
    /// 2. First `https?://` URL found in `location.displayName` (Zoom et al.)
    /// 3. `None`
    pub fn join_url(&self) -> Option<&str> {
        if let Some(url) = self
            .online_meeting
            .as_ref()
            .and_then(|m| m.join_url.as_deref())
        {
            return Some(url);
        }

        static URL_RE: OnceLock<Regex> = OnceLock::new();
        let re = URL_RE.get_or_init(|| Regex::new(r"https?://\S+").unwrap());

        self.location
            .as_ref()
            .and_then(|l| l.display_name.as_deref())
            .and_then(|s| re.find(s))
            .map(|m| m.as_str().trim_end_matches(|c: char| !c.is_alphanumeric() && c != '/'))
    }
}

#[derive(Deserialize)]
struct ListResponse {
    value: Vec<Event>,
}

// ---------------------------------------------------------------------------
// API
// ---------------------------------------------------------------------------

const DEFAULT_SELECT: &str =
    "id,subject,start,end,organizer,onlineMeeting,location,webLink";

/// List calendar events within [start, end) using calendarView.
/// Handles recurring events correctly (unlike /me/events).
pub async fn list_events(
    client: &GraphClient,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<Vec<Event>> {
    let start_str = start.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let end_str = end.format("%Y-%m-%dT%H:%M:%SZ").to_string();

    let mut params = HashMap::new();
    params.insert("startDateTime", start_str.as_str());
    params.insert("endDateTime", end_str.as_str());
    params.insert("$orderby", "start/dateTime");
    params.insert("$select", DEFAULT_SELECT);
    params.insert("$top", "100");

    let resp: ListResponse = client.get("/me/calendarView", &params).await?;
    Ok(resp.value)
}

// ---------------------------------------------------------------------------
// Create
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct EventBody {
    #[serde(rename = "contentType")]
    pub content_type: String,
    pub content: String,
}

#[derive(Serialize)]
pub struct CreateEventBody {
    pub subject: String,
    pub start: EventDateTime,
    pub end: EventDateTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<EventBody>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attendees: Option<Vec<CreateAttendee>>,
}

#[derive(Serialize)]
pub struct CreateAttendee {
    #[serde(rename = "emailAddress")]
    pub email_address: EmailAddress,
    #[serde(rename = "type")]
    pub attendee_type: String,
}

pub async fn create_event(client: &GraphClient, body: &CreateEventBody) -> Result<Event> {
    client.post("/me/events", body).await
}

/// Get a single event by ID.
pub async fn get_event(client: &GraphClient, event_id: &str) -> Result<Event> {
    let path = format!("/me/events/{event_id}");
    let mut params = HashMap::new();
    params.insert("$select", concat!(
        "id,subject,start,end,organizer,onlineMeeting,location,webLink,attendees"
    ));
    client.get(&path, &params).await
}
