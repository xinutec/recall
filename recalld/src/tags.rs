//! Tags: words a person marks their sessions with, to filter by. Each is made
//! once by its owner, with a colour and a description, and sessions point at it.
//! A session's tags are its owner's only.

use crate::{reads, route, work};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

crate::statements! {
    CATALOG: Meaning =
        "SELECT t.id, t.name, t.color, t.description,
                (SELECT count(*) FROM session_tags s WHERE s.tag_id = t.id)
         FROM tags t ORDER BY t.name COLLATE NOCASE";
    OF_SESSION: Meaning =
        "SELECT t.id, t.name, t.color FROM session_tags s JOIN tags t ON t.id = s.tag_id
         WHERE s.source_id = ?1 ORDER BY t.name COLLATE NOCASE";
    CREATE: Meaning =
        "INSERT INTO tags (owner, name, color, description) VALUES (?1, ?2, ?3, ?4)";
    UPDATE: Meaning =
        "UPDATE tags SET name = ?3, color = ?4, description = ?5 WHERE id = ?1 AND owner IS ?2";
    UNTAG_ALL: Meaning =
        "DELETE FROM session_tags WHERE tag_id = (SELECT id FROM tags WHERE id = ?1 AND owner IS ?2)";
    DELETE: Meaning = "DELETE FROM tags WHERE id = ?1 AND owner IS ?2";
    UNTAG_SESSION: Meaning = "DELETE FROM session_tags WHERE source_id = ?1";
    /// Only a tag of the session's own owner; nothing for any other id.
    TAG_SESSION: Meaning =
        "INSERT OR IGNORE INTO session_tags (source_id, tag_id)
         SELECT ?1, id FROM tags
         WHERE id = ?2 AND owner IS (SELECT owner FROM sources WHERE id = ?1)";
    OWNED_BY_SESSIONS_OWNER: Meaning =
        "SELECT count(*) FROM tags
         WHERE id = ?2 AND owner IS (SELECT owner FROM sources WHERE id = ?1)";
}

/// A tag's name: trimmed, its inner spaces one each, 1 to [`Self::MAX_CHARS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name(String);

impl Name {
    pub const MAX_CHARS: usize = 40;

    /// # Errors
    /// Empty, or longer than [`Self::MAX_CHARS`].
    pub fn parse(raw: &str) -> Result<Self, String> {
        let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            return Err("a tag needs a name".to_owned());
        }
        if name.chars().count() > Self::MAX_CHARS {
            return Err(format!(
                "a tag's name is at most {} characters",
                Self::MAX_CHARS
            ));
        }
        Ok(Self(name))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A colour as six hex digits, lower case, without the `#`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Color(String);

impl Color {
    /// `#` optional, either case.
    ///
    /// # Errors
    /// Anything but six hex digits.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let hex = raw.trim().trim_start_matches('#').to_ascii_lowercase();
        if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            Ok(Self(hex))
        } else {
            Err(format!(
                "a colour is six hex digits, such as 1f883d, not {raw:?}"
            ))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub const DESCRIPTION_MAX_CHARS: usize = 100;

/// What a tag is, as its owner sets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub name: Name,
    pub color: Color,
    pub description: String,
}

impl Spec {
    /// # Errors
    /// The first field recall would refuse, and why.
    pub fn parse(name: &str, color: &str, description: &str) -> Result<Self, String> {
        let description = description.trim().to_owned();
        if description.chars().count() > DESCRIPTION_MAX_CHARS {
            return Err(format!(
                "a description is at most {DESCRIPTION_MAX_CHARS} characters"
            ));
        }
        Ok(Self {
            name: Name::parse(name)?,
            color: Color::parse(color)?,
            description,
        })
    }
}

crate::line::stored_id!(
    /// A tag (`tags.id`).
    TagId
);

#[derive(Debug, Clone, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, rename = "Tag")]
pub struct TagOut {
    pub id: TagId,
    pub name: String,
    /// Six hex digits, no `#`.
    pub color: String,
    pub description: String,
    /// How many sessions carry it.
    pub sessions: i64,
}

#[derive(Debug, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, rename = "TagList")]
pub struct TagsOut {
    /// The asker's tags, by name.
    pub items: Vec<TagOut>,
}

/// A tag as a session shows it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, rename = "SessionTag")]
pub struct SessionTag {
    pub id: TagId,
    pub name: String,
    pub color: String,
}

#[derive(Debug)]
pub enum TagError {
    /// No such tag of the asker's, or no such session.
    Missing,
    /// The owner already has a tag of that name, in some case.
    Taken,
    /// A tag that is not the session's owner's.
    Unknown(TagId),
    NotAnUpload,
    Db(rusqlite::Error),
}

impl From<rusqlite::Error> for TagError {
    fn from(err: rusqlite::Error) -> Self {
        match err {
            rusqlite::Error::SqliteFailure(e, _)
                if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
            {
                Self::Taken
            }
            err => Self::Db(err),
        }
    }
}

impl From<crate::sessions::SessionError> for TagError {
    fn from(err: crate::sessions::SessionError) -> Self {
        use crate::sessions::SessionError as E;
        match err {
            E::NotAnUpload => Self::NotAnUpload,
            E::Db(err) => Self::Db(err),
            E::Missing | E::NoAudio | E::Write(_) => Self::Missing,
        }
    }
}

impl TagError {
    fn into_response(self, what: &str) -> Response {
        match self {
            Self::Missing => (StatusCode::NOT_FOUND, "no such tag").into_response(),
            Self::Taken => {
                (StatusCode::CONFLICT, "there is a tag of that name already").into_response()
            }
            Self::Unknown(id) => (
                StatusCode::BAD_REQUEST,
                format!("no tag {id} of this session's owner"),
            )
                .into_response(),
            Self::NotAnUpload => {
                (StatusCode::BAD_REQUEST, "not an uploaded session").into_response()
            }
            Self::Db(err) => route::faulted(what, &err),
        }
    }
}

/// Every tag `conn` sees, by name: the viewer's, through its views.
///
/// # Errors
/// If the database refuses.
pub fn catalog(conn: &Connection) -> rusqlite::Result<TagsOut> {
    let items = CATALOG
        .prepare(conn)?
        .query_map([], |r| {
            Ok(TagOut {
                id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
                description: r.get(3)?,
                sessions: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(TagsOut { items })
}

/// `source`'s tags, by name.
///
/// # Errors
/// If the database refuses.
pub fn of_session(conn: &Connection, source: &str) -> rusqlite::Result<Vec<SessionTag>> {
    OF_SESSION
        .prepare(conn)?
        .query_map([source], |r| {
            Ok(SessionTag {
                id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
            })
        })?
        .collect()
}

/// Make a tag of `owner`'s; its id.
///
/// # Errors
/// [`TagError::Taken`] for a name `owner` already uses.
pub fn create(conn: &Connection, owner: Option<&str>, spec: &Spec) -> Result<TagId, TagError> {
    CREATE.execute(
        conn,
        (
            owner,
            spec.name.as_str(),
            spec.color.as_str(),
            &spec.description,
        ),
    )?;
    Ok(TagId::from_stored(conn.last_insert_rowid()))
}

/// Rename, recolour or redescribe one of `owner`'s tags.
///
/// # Errors
/// [`TagError::Missing`] for a tag not `owner`'s; [`TagError::Taken`] for a
/// name another of theirs has.
pub fn update(
    conn: &Connection,
    owner: Option<&str>,
    id: TagId,
    spec: &Spec,
) -> Result<(), TagError> {
    let changed = UPDATE.execute(
        conn,
        (
            id,
            owner,
            spec.name.as_str(),
            spec.color.as_str(),
            &spec.description,
        ),
    )?;
    if changed == 0 {
        return Err(TagError::Missing);
    }
    Ok(())
}

/// Remove one of `owner`'s tags, and it from every session.
///
/// # Errors
/// [`TagError::Missing`] for a tag not `owner`'s.
pub fn delete(conn: &Connection, owner: Option<&str>, id: TagId) -> Result<(), TagError> {
    let tx = crate::sql::write_shared(conn)?;
    UNTAG_ALL.execute(&tx, (id, owner))?;
    if DELETE.execute(&tx, (id, owner))? == 0 {
        return Err(TagError::Missing);
    }
    tx.commit()?;
    Ok(())
}

/// Replace `source`'s tags with `ids`; none clears them.
///
/// # Errors
/// [`TagError::Unknown`] for a tag that is not the session's owner's; nothing
/// changes then.
pub fn set_for_session(conn: &Connection, source: &str, ids: &[TagId]) -> Result<(), TagError> {
    crate::sessions::require_upload(conn, source)?;
    let tx = crate::sql::write_shared(conn)?;
    for &id in ids {
        let owned: i64 = OWNED_BY_SESSIONS_OWNER.query_row(&tx, (source, id), |r| r.get(0))?;
        if owned == 0 {
            return Err(TagError::Unknown(id));
        }
    }
    UNTAG_SESSION.execute(&tx, [source])?;
    for &id in ids {
        TAG_SESSION.execute(&tx, (source, id))?;
    }
    tx.commit()?;
    Ok(())
}

/// Give `source` each of `ids` it lacks that is its owner's, keeping those it
/// has: an upload sent again must not undo a tag set since, and a tag deleted
/// while a recording waited on a phone is no longer there to give.
///
/// # Errors
/// If the database refuses.
pub fn add_for_upload(conn: &Connection, source: &str, ids: &[TagId]) -> rusqlite::Result<()> {
    for &id in ids {
        TAG_SESSION.execute(conn, (source, id))?;
    }
    Ok(())
}

// --- HTTP -------------------------------------------------------------------

#[derive(Deserialize, ts_rs::TS)]
#[ts(export, rename = "TagRequest")]
pub struct TagIn {
    name: String,
    /// Six hex digits; a leading `#` is dropped.
    color: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize, ts_rs::TS)]
#[ts(export, rename = "SessionTagsRequest")]
pub struct SessionTagsIn {
    /// The ids of every tag the session should have; empty clears them.
    tags: Vec<TagId>,
}

/// `GET /api/tags`: the asker's tags, also read by a recorder's own token for
/// its picker.
pub async fn catalog_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    let root = st.root.clone();
    route::json("tags", move || {
        catalog(&reads::open_as(&root, viewer.as_ref())?)
    })
    .await
}

/// The asker's tag `id`, as the catalog shows it.
fn one(
    root: &std::path::Path,
    viewer: Option<&crate::webauth::Viewer>,
    id: TagId,
) -> Result<TagOut, TagError> {
    catalog(&reads::open_as(root, viewer)?)?
        .items
        .into_iter()
        .find(|t| t.id == id)
        .ok_or(TagError::Missing)
}

/// `POST /api/tags`: make a tag of the asker's.
pub async fn create_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    axum::Json(body): axum::Json<TagIn>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    let spec = match Spec::parse(&body.name, &body.color, &body.description) {
        Ok(spec) => spec,
        Err(why) => return (StatusCode::BAD_REQUEST, why).into_response(),
    };
    let root = st.root.clone();
    match tokio::task::spawn_blocking(move || {
        let owner = viewer.as_ref().map(|v| v.user_id.as_str());
        let id = create(&work::open_write(&root)?, owner, &spec)?;
        one(&root, viewer.as_ref(), id)
    })
    .await
    {
        Ok(Ok(tag)) => axum::Json(tag).into_response(),
        Ok(Err(err)) => err.into_response("tag create"),
        Err(err) => route::faulted("tag create task", &err),
    }
}

/// `PATCH /api/tags/{id}`: rename, recolour or redescribe it.
pub async fn update_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    Path(id): Path<TagId>,
    axum::Json(body): axum::Json<TagIn>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    let spec = match Spec::parse(&body.name, &body.color, &body.description) {
        Ok(spec) => spec,
        Err(why) => return (StatusCode::BAD_REQUEST, why).into_response(),
    };
    let root = st.root.clone();
    match tokio::task::spawn_blocking(move || {
        let owner = viewer.as_ref().map(|v| v.user_id.as_str());
        update(&work::open_write(&root)?, owner, id, &spec)?;
        one(&root, viewer.as_ref(), id)
    })
    .await
    {
        Ok(Ok(tag)) => axum::Json(tag).into_response(),
        Ok(Err(err)) => err.into_response("tag update"),
        Err(err) => route::faulted("tag update task", &err),
    }
}

/// `DELETE /api/tags/{id}`: remove it, and it from every session.
pub async fn delete_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    Path(id): Path<TagId>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    let root = st.root.clone();
    match tokio::task::spawn_blocking(move || {
        let owner = viewer.as_ref().map(|v| v.user_id.as_str());
        delete(&work::open_write(&root)?, owner, id)
    })
    .await
    {
        Ok(Ok(())) => route::ack(),
        Ok(Err(err)) => err.into_response("tag delete"),
        Err(err) => route::faulted("tag delete task", &err),
    }
}

/// `PUT /api/sessions/{source}/tags`: replace the session's tags.
pub async fn session_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    Path(source): Path<String>,
    axum::Json(body): axum::Json<SessionTagsIn>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    if let Err(refused) = crate::reads::check(
        &st.root,
        viewer.as_ref(),
        vec![crate::reads::Target::Source(source.clone())],
    )
    .await
    {
        return refused;
    }
    let root = st.root.clone();
    match tokio::task::spawn_blocking(move || {
        set_for_session(&work::open_write(&root)?, &source, &body.tags)
    })
    .await
    {
        Ok(Ok(())) => route::ack(),
        Ok(Err(err)) => err.into_response("session tags"),
        Err(err) => route::faulted("session tags task", &err),
    }
}

/// An upload's `tag` fields: each a tag id.
///
/// # Errors
/// A field that is not a number.
pub fn parse_ids(raw: &[String]) -> Result<Vec<TagId>, String> {
    raw.iter()
        .map(|t| {
            t.trim()
                .parse()
                .map(TagId::from_stored)
                .map_err(|_| format!("a tag is given by its id, not {t:?}"))
        })
        .collect()
}
