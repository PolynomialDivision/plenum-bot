use super::*;
use anyhow::Context;
use std::sync::Mutex as StdMutex;

#[derive(Default)]
pub struct FakeWiki {
    pub docs: StdMutex<Vec<(Doc, bool)>>, // (doc, deleted)
    pub collections: StdMutex<Vec<(String, String)>>,
    /// (collection, access) as last set
    pub access: StdMutex<Vec<(String, Access)>>,
    /// the wiki's groups, and (collection, group) grants
    pub groups: StdMutex<Vec<String>>,
    pub grants: StdMutex<Vec<(String, String)>>,
    pub fail: StdMutex<bool>,
    /// changes of a document's text (replace, patch, append)
    pub writes: StdMutex<u32>,
    /// (pin, collection, document); `no_pins`: the key has no pins.*
    pub pins: StdMutex<Vec<(String, String, String)>>,
    pub pin_calls: StdMutex<u32>,
    pub no_pins: StdMutex<bool>,
    /// documents.update refused (an archived document)
    pub no_replace: StdMutex<bool>,
    /// documents.delete calls (ids)
    pub deleted: StdMutex<Vec<String>>,
    /// The next documents.update is applied but its answer lost (a timeout); with
    /// `lose_read_back` the read after it fails instead.
    pub lose_answer: StdMutex<bool>,
    pub lose_read_back: StdMutex<bool>,
    pub fail_next_read: StdMutex<bool>,
    /// The next documents.create is applied but its answer lost.
    pub lose_create: StdMutex<bool>,
    /// The next append is applied but its answer lost.
    pub lose_append: StdMutex<bool>,
    /// A person's save that lands between the bot's read and its next patch: this text of
    /// the document (first) replaced by the second, just before the patch is looked at.
    pub race: StdMutex<Option<(String, String)>>,
    /// documents.update refused for appends to the document with this title (403)
    pub no_append_to: StdMutex<Option<String>>,
    /// At the next append: a directory made in this file's place, so every save after it
    /// stops at that file (a full disk, a kill between two files).
    pub block_after_append: StdMutex<Option<std::path::PathBuf>>,
}

impl FakeWiki {
    pub fn by_title(&self, title: &str) -> Option<Doc> {
        self.docs
            .lock()
            .unwrap()
            .iter()
            .find(|(d, del)| d.title == title && !del)
            .map(|(d, _)| d.clone())
    }
    fn check(&self) -> Result<()> {
        if *self.fail.lock().unwrap() {
            anyhow::bail!("wiki down");
        }
        Ok(())
    }
}

impl Wiki for FakeWiki {
    async fn ensure_collection(
        &self,
        known: Option<&str>,
        name: &str,
        access: Access,
        _group: Option<&str>,
    ) -> Result<String> {
        self.check()?;
        let mut c = self.collections.lock().unwrap();
        let found = known
            .and_then(|k| c.iter().position(|(id, _)| id == k))
            .or_else(|| {
                (access != Access::Private)
                    .then(|| c.iter().position(|(_, n)| n == name))
                    .flatten()
            });
        let id = match found {
            Some(i) => {
                c[i].1 = name.to_owned();
                c[i].0.clone()
            }
            None => {
                let id = format!("col-{}", c.len());
                c.push((id.clone(), name.to_owned()));
                id
            }
        };
        let mut a = self.access.lock().unwrap();
        a.retain(|(c, _)| c != &id);
        a.push((id.clone(), access));
        Ok(id)
    }
    async fn grant_group(&self, collection_id: &str, group: &str) -> Result<bool> {
        self.check()?;
        if !self.groups.lock().unwrap().iter().any(|g| g == group) {
            return Ok(false);
        }
        let mut g = self.grants.lock().unwrap();
        let grant = (collection_id.to_owned(), group.to_owned());
        if !g.contains(&grant) {
            g.push(grant);
        }
        Ok(true)
    }
    async fn pins(&self, collection_id: &str) -> Result<Option<Vec<(String, String)>>> {
        self.check()?;
        *self.pin_calls.lock().unwrap() += 1;
        if *self.no_pins.lock().unwrap() {
            return Ok(None);
        }
        Ok(Some(
            self.pins
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, c, _)| c == collection_id)
                .map(|(p, _, d)| (p.clone(), d.clone()))
                .collect(),
        ))
    }
    async fn pin(&self, collection_id: &str, doc_id: &str) -> Result<bool> {
        self.check()?;
        *self.pin_calls.lock().unwrap() += 1;
        if *self.no_pins.lock().unwrap() {
            return Ok(false);
        }
        let mut pins = self.pins.lock().unwrap();
        if !pins
            .iter()
            .any(|(_, c, d)| c == collection_id && d == doc_id)
        {
            let id = format!("pin-{}", pins.len());
            pins.push((id, collection_id.to_owned(), doc_id.to_owned()));
        }
        Ok(true)
    }
    async fn unpin(&self, pin_id: &str) -> Result<bool> {
        self.check()?;
        *self.pin_calls.lock().unwrap() += 1;
        if *self.no_pins.lock().unwrap() {
            return Ok(false);
        }
        self.pins.lock().unwrap().retain(|(p, _, _)| p != pin_id);
        Ok(true)
    }
    async fn rename(&self, id: &str, title: &str) -> Result<()> {
        self.check()?;
        let mut docs = self.docs.lock().unwrap();
        let (d, _) = docs
            .iter_mut()
            .find(|(d, _)| d.id == id)
            .context("no doc")?;
        d.title = title.to_owned();
        d.untouched = false;
        Ok(())
    }
    async fn replace(&self, id: &str, text: &str) -> Result<()> {
        self.check()?;
        if *self.no_replace.lock().unwrap() {
            anyhow::bail!("Outline 403 authorization_error");
        }
        let mut docs = self.docs.lock().unwrap();
        let (d, _) = docs
            .iter_mut()
            .find(|(d, _)| d.id == id)
            .context("no doc")?;
        d.text = text.to_owned();
        *self.writes.lock().unwrap() += 1;
        d.untouched = false;
        if std::mem::take(&mut *self.lose_answer.lock().unwrap()) {
            anyhow::bail!("operation timed out");
        }
        if std::mem::take(&mut *self.lose_read_back.lock().unwrap()) {
            *self.fail_next_read.lock().unwrap() = true;
        }
        Ok(())
    }
    async fn find_doc(&self, collection_id: &str, title: &str) -> Result<Option<Doc>> {
        self.check()?;
        Ok(self
            .docs
            .lock()
            .unwrap()
            .iter()
            .find(|(d, del)| {
                // like documents.list as the client reads it: an archived one is none
                !del && !d.archived
                    && d.title == title
                    && d.collection_id.as_deref() == Some(collection_id)
            })
            .map(|(d, _)| d.clone()))
    }
    async fn create_doc(
        &self,
        id: &str,
        collection_id: &str,
        parent_id: Option<&str>,
        title: &str,
        text: &str,
    ) -> Result<Doc> {
        self.check()?;
        let mut docs = self.docs.lock().unwrap();
        if docs.iter().any(|(d, _)| d.id == id) {
            anyhow::bail!("id must be unique");
        }
        let d = Doc {
            id: id.to_owned(),
            title: title.to_owned(),
            text: text.to_owned(),
            url: format!("/doc/{}", title.to_lowercase().replace(' ', "-")),
            untouched: true,
            archived: false,
            collection_id: Some(collection_id.to_owned()),
            parent_id: parent_id.map(str::to_owned),
        };
        docs.push((d.clone(), false));
        if std::mem::take(&mut *self.lose_create.lock().unwrap()) {
            anyhow::bail!("operation timed out");
        }
        Ok(d)
    }
    async fn doc(&self, id: &str) -> Result<Option<Doc>> {
        self.check()?;
        if std::mem::take(&mut *self.fail_next_read.lock().unwrap()) {
            anyhow::bail!("operation timed out");
        }
        Ok(self
            .docs
            .lock()
            .unwrap()
            .iter()
            .find(|(d, del)| d.id == id && !del)
            .map(|(d, _)| d.clone()))
    }
    async fn patch(&self, id: &str, find: &str, text: &str) -> Result<bool> {
        self.check()?;
        let mut docs = self.docs.lock().unwrap();
        let (d, _) = docs
            .iter_mut()
            .find(|(d, _)| d.id == id)
            .context("no doc")?;
        if d.archived {
            anyhow::bail!("Outline 403 authorization_error");
        }
        if let Some((old, new)) = self.race.lock().unwrap().take() {
            d.text = d.text.replacen(&old, &new, 1);
        }
        if !d.text.contains(find) {
            return Ok(false);
        }
        d.text = d.text.replacen(find, text, 1);
        *self.writes.lock().unwrap() += 1;
        d.untouched = false;
        if std::mem::take(&mut *self.lose_answer.lock().unwrap()) {
            anyhow::bail!("operation timed out");
        }
        if std::mem::take(&mut *self.lose_read_back.lock().unwrap()) {
            *self.fail_next_read.lock().unwrap() = true;
        }
        Ok(true)
    }
    async fn append(&self, id: &str, text: &str) -> Result<()> {
        self.check()?;
        let mut docs = self.docs.lock().unwrap();
        let (d, _) = docs
            .iter_mut()
            .find(|(d, _)| d.id == id)
            .context("no doc")?;
        if d.archived || self.no_append_to.lock().unwrap().as_deref() == Some(d.title.as_str()) {
            anyhow::bail!("Outline 403 authorization_error");
        }
        d.text.push_str(text);
        *self.writes.lock().unwrap() += 1;
        d.untouched = false;
        if std::mem::take(&mut *self.lose_append.lock().unwrap()) {
            anyhow::bail!("timeout");
        }
        if let Some(path) = self.block_after_append.lock().unwrap().take() {
            let _ = std::fs::remove_file(&path);
            std::fs::create_dir(&path).unwrap();
        }
        Ok(())
    }
    fn link(&self, path: &str) -> String {
        format!("https://wiki.test{path}")
    }
    async fn archive(&self, id: &str) -> Result<bool> {
        self.check()?;
        let mut docs = self.docs.lock().unwrap();
        match docs.iter_mut().find(|(d, del)| d.id == id && !del) {
            Some((d, _)) => {
                d.archived = true;
                Ok(true)
            }
            None => Ok(false),
        }
    }
    async fn delete(&self, id: &str) -> Result<bool> {
        self.check()?;
        self.deleted.lock().unwrap().push(id.to_owned());
        let mut docs = self.docs.lock().unwrap();
        match docs.iter_mut().find(|(d, del)| d.id == id && !del) {
            Some((_, del)) => {
                *del = true;
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

/// A thread reply: (room, thread, event, text, txn).
pub type Reply = (String, String, String, String, String);

#[derive(Default)]
pub struct FakeChat {
    pub sent: StdMutex<Vec<(String, String, String)>>, // (room, text, txn)
    /// (txn, accounts) of every message that pinged someone
    pub pinged: StdMutex<Vec<(String, Vec<String>)>>,
    pub fail: StdMutex<bool>,
    /// (room, member) of every room
    pub members: StdMutex<Vec<(String, Member)>>,
    /// accounts an invitation fails for (they do not exist)
    pub unknown: StdMutex<Vec<String>>,
    /// accounts the rooms' invitations fail for, while a direct message reaches them (a
    /// room their server may not join, say)
    pub uninvitable: StdMutex<Vec<String>>,
    /// accounts whose private chat the server cannot judge now ([`AskAgain`])
    pub unsure: StdMutex<Vec<String>>,
    pub removed: StdMutex<Vec<(String, String, String)>>, // (room, user, reason)
    /// (key, text) of every notice to the admins
    pub admin_notes: StdMutex<Vec<(String, String)>>,
    /// (account, text, key) of every message to a person
    pub dms: StdMutex<Vec<(String, String, String)>>,
    /// (alias, room)
    pub aliases: StdMutex<Vec<(String, String)>>,
    /// What each message into a room was (by transaction ID).
    pub notices: StdMutex<Vec<(String, Notice)>>,
    /// (room, event, text, txn) of each edit (a resend of a txn is dropped).
    pub edits: StdMutex<Vec<(String, String, String, String)>>,
    /// (room, event, key, txn) of each reaction; their IDs are `$rx-<n>`.
    pub reactions: StdMutex<Vec<(String, String, String, String)>>,
    /// The reactions taken back (their IDs).
    pub unreacted: StdMutex<Vec<String>>,
    /// (room, thread, event, text, txn) of each thread reply; their IDs are `$re-<n>`.
    pub replies: StdMutex<Vec<Reply>>,
    /// The room's pinned events, whether the bot may pin, and its calls.
    pub room_pins: StdMutex<Vec<(String, String)>>,
    pub no_room_pins: StdMutex<bool>,
    pub pin_events: StdMutex<u32>,
}

impl FakeChat {
    /// The kinds of message that went into rooms, in order.
    pub fn kinds(&self) -> Vec<Notice> {
        self.notices
            .lock()
            .unwrap()
            .iter()
            .map(|(_, n)| *n)
            .collect()
    }

    /// The text an event shows now (its last edit).
    pub fn shown(&self, event: &str) -> Option<String> {
        let edits = self.edits.lock().unwrap();
        if let Some((_, _, t, _)) = edits.iter().rev().find(|(_, e, _, _)| e == event) {
            return Some(t.clone());
        }
        if let Some(n) = event.strip_prefix("$re-") {
            let n: usize = n.parse().ok()?;
            return self.replies.lock().unwrap().get(n).map(|r| r.3.clone());
        }
        let n: usize = event.strip_prefix("$ev-")?.parse().ok()?;
        self.sent.lock().unwrap().get(n).map(|(_, t, _)| t.clone())
    }

    /// The events pinned in `room`, in order.
    pub fn pinned_in(&self, room: &str) -> Vec<String> {
        (self.room_pins.lock().unwrap().iter())
            .filter(|(r, _)| r == room)
            .map(|(_, e)| e.clone())
            .collect()
    }

    pub fn texts(&self) -> Vec<String> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .map(|(_, t, _)| t.clone())
            .collect()
    }
}

impl Chat for FakeChat {
    async fn send(&self, room: &RoomId, markdown: &str, notice: Notice, txn: &str) -> Result<()> {
        self.post(room, markdown, notice, txn).await.map(|_| ())
    }
    async fn post(
        &self,
        room: &RoomId,
        markdown: &str,
        notice: Notice,
        txn: &str,
    ) -> Result<String> {
        if *self.fail.lock().unwrap() {
            anyhow::bail!("matrix down");
        }
        let mut sent = self.sent.lock().unwrap();
        // like a homeserver: a resend with the same transaction ID is dropped
        let i = match sent.iter().position(|(_, _, t)| t == txn) {
            Some(i) => i,
            None => {
                sent.push((room.to_string(), markdown.to_owned(), txn.to_owned()));
                self.notices.lock().unwrap().push((txn.to_owned(), notice));
                sent.len() - 1
            }
        };
        Ok(format!("$ev-{i}"))
    }
    async fn edit(&self, room: &RoomId, event: &str, markdown: &str, txn: &str) -> Result<()> {
        if *self.fail.lock().unwrap() {
            anyhow::bail!("matrix down");
        }
        let mut edits = self.edits.lock().unwrap();
        if !edits.iter().any(|(_, _, _, t)| t == txn) {
            edits.push((
                room.to_string(),
                event.to_owned(),
                markdown.to_owned(),
                txn.to_owned(),
            ));
        }
        Ok(())
    }
    async fn send_mentioning(
        &self,
        room: &RoomId,
        markdown: &str,
        users: &[OwnedUserId],
        notice: Notice,
        txn: &str,
    ) -> Result<String> {
        let event = self.post(room, markdown, notice, txn).await?;
        if !users.is_empty() {
            self.pinged.lock().unwrap().push((
                txn.to_owned(),
                users.iter().map(|u| u.to_string()).collect(),
            ));
        }
        Ok(event)
    }
    async fn react(&self, room: &RoomId, event: &str, key: &str, txn: &str) -> Result<String> {
        if *self.fail.lock().unwrap() {
            anyhow::bail!("matrix down");
        }
        let mut r = self.reactions.lock().unwrap();
        let i = match r.iter().position(|(_, _, _, t)| t == txn) {
            Some(i) => i,
            None => {
                r.push((room.to_string(), event.into(), key.into(), txn.into()));
                r.len() - 1
            }
        };
        Ok(format!("$rx-{i}"))
    }
    async fn unreact(&self, _room: &RoomId, reaction: &str, _txn: &str) -> Result<()> {
        if *self.fail.lock().unwrap() {
            anyhow::bail!("matrix down");
        }
        let mut u = self.unreacted.lock().unwrap();
        if !u.iter().any(|r| r == reaction) {
            u.push(reaction.to_owned());
        }
        Ok(())
    }
    async fn reply(
        &self,
        room: &RoomId,
        thread: &str,
        event: &str,
        markdown: &str,
        txn: &str,
    ) -> Result<String> {
        if *self.fail.lock().unwrap() {
            anyhow::bail!("matrix down");
        }
        let mut r = self.replies.lock().unwrap();
        let i = match r.iter().position(|x| x.4 == txn) {
            Some(i) => i,
            None => {
                r.push((
                    room.to_string(),
                    thread.into(),
                    event.into(),
                    markdown.into(),
                    txn.into(),
                ));
                r.len() - 1
            }
        };
        Ok(format!("$re-{i}"))
    }
    async fn set_pins(&self, room: &RoomId, pin: Option<&str>, unpin: &[String]) -> Result<bool> {
        if *self.fail.lock().unwrap() {
            anyhow::bail!("matrix down");
        }
        *self.pin_events.lock().unwrap() += 1;
        if *self.no_room_pins.lock().unwrap() {
            return Ok(false);
        }
        let mut pins = self.room_pins.lock().unwrap();
        pins.retain(|(r, e)| r != room.as_str() || !(unpin.contains(e) || Some(e.as_str()) == pin));
        if let Some(e) = pin {
            pins.push((room.to_string(), e.to_owned()));
        }
        Ok(true)
    }
    async fn members(&self, room: &RoomId) -> Result<Vec<Member>> {
        Ok(self
            .members
            .lock()
            .unwrap()
            .iter()
            .filter(|(r, _)| r == room.as_str())
            .map(|(_, m)| m.clone())
            .collect())
    }
    async fn invite(&self, room: &RoomId, user: &UserId) -> Result<()> {
        if self
            .unknown
            .lock()
            .unwrap()
            .iter()
            .any(|u| u == user.as_str())
        {
            anyhow::bail!("M_NOT_FOUND");
        }
        if self
            .uninvitable
            .lock()
            .unwrap()
            .iter()
            .any(|u| u == user.as_str())
        {
            anyhow::bail!("M_FORBIDDEN");
        }
        self.members.lock().unwrap().push((
            room.to_string(),
            Member {
                id: user.to_owned(),
                admin: false,
                joined: false,
            },
        ));
        Ok(())
    }
    async fn remove(&self, room: &RoomId, user: &UserId, reason: &str) -> Result<()> {
        self.members
            .lock()
            .unwrap()
            .retain(|(r, m)| !(r == room.as_str() && m.id == user));
        self.removed
            .lock()
            .unwrap()
            .push((room.to_string(), user.to_string(), reason.to_owned()));
        Ok(())
    }
    async fn tell_admins(&self, markdown: &str, key: &str) -> Result<()> {
        if *self.fail.lock().unwrap() {
            anyhow::bail!("matrix down");
        }
        let mut notes = self.admin_notes.lock().unwrap();
        // like a homeserver: a resend with the same transaction ID is dropped
        if !notes.iter().any(|(k, _)| k == key) {
            notes.push((key.to_owned(), markdown.to_owned()));
        }
        Ok(())
    }
    async fn message_person(&self, user: &UserId, markdown: &str, key: &str) -> Result<()> {
        if *self.fail.lock().unwrap()
            || self
                .unknown
                .lock()
                .unwrap()
                .iter()
                .any(|u| u == user.as_str())
        {
            anyhow::bail!("M_NOT_FOUND");
        }
        if self
            .unsure
            .lock()
            .unwrap()
            .iter()
            .any(|u| u == user.as_str())
        {
            return Err(AskAgain.into());
        }
        let mut dms = self.dms.lock().unwrap();
        if !dms.iter().any(|(_, _, k)| k == key) {
            dms.push((user.to_string(), markdown.to_owned(), key.to_owned()));
        }
        Ok(())
    }
    async fn resolve_alias(&self, alias: &str) -> Result<OwnedRoomId> {
        let aliases = self.aliases.lock().unwrap();
        let (_, room) = aliases
            .iter()
            .find(|(a, _)| a == alias)
            .context("M_NOT_FOUND")?;
        Ok(room.as_str().try_into()?)
    }
}
