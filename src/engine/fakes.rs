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
    /// documents.info calls (ids), in order
    pub reads: StdMutex<Vec<String>>,
    /// Every text written comes back in the wiki's own spelling ([`respelled`]).
    pub respell: StdMutex<bool>,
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

/// A text as Outline gives it back: its own list marks, and an empty line before a list
/// inside a list (checklists keep their mark).
pub fn respelled(text: &str) -> String {
    let mut out = String::new();
    let mut last_was_item = false;
    for line in text.split_inclusive('\n') {
        let inner = line.trim_start_matches(' ');
        let indent = line.len() - inner.len();
        match inner.strip_prefix("- ") {
            Some(rest) if !rest.starts_with('[') => {
                if indent > 0 && last_was_item {
                    out.push('\n');
                }
                out.push_str(&line[..indent]);
                out.push_str("* ");
                out.push_str(rest);
                last_was_item = true;
            }
            _ => {
                out.push_str(line);
                last_was_item = false;
            }
        }
    }
    out
}

impl FakeWiki {
    /// After a write to `d`: the text as the wiki keeps it.
    fn kept(&self, d: &mut Doc) {
        if *self.respell.lock().unwrap() {
            d.text = respelled(&d.text);
        }
    }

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
        self.kept(d);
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
        self.reads.lock().unwrap().push(id.to_owned());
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
        self.kept(d);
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
        self.kept(d);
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

#[derive(Default)]
pub struct FakeChat {
    /// Everything that went into a room: (room, plain text, txn). Only the start of a
    /// meeting can ([`Chat::announce_start`]); a resend of a txn is dropped, as by a
    /// homeserver.
    pub sent: StdMutex<Vec<(String, String, String)>>,
    /// The same messages as they were given.
    pub starts: StdMutex<Vec<crate::protocol::StartNotice>>,
    pub fail: StdMutex<bool>,
    /// (room, member) of every room
    pub members: StdMutex<Vec<(String, Member)>>,
    /// accounts an invitation fails for (they do not exist)
    pub unknown: StdMutex<Vec<String>>,
    /// accounts the rooms' invitations fail for, while a direct message reaches them (a
    /// room their server may not join, say)
    pub uninvitable: StdMutex<Vec<String>>,
    /// accounts a removal fails for, and rooms whose members cannot be read
    pub unremovable: StdMutex<Vec<String>>,
    pub unreadable: StdMutex<Vec<String>>,
    /// accounts whose private chat the server cannot judge now ([`AskAgain`])
    pub unsure: StdMutex<Vec<String>>,
    pub removed: StdMutex<Vec<(String, String, String)>>, // (room, user, reason)
    /// (key, text) of every notice to the admins
    pub admin_notes: StdMutex<Vec<(String, String)>>,
    /// (account, text, key) of every message to a person
    pub dms: StdMutex<Vec<(String, String, String)>>,
    /// (alias, room)
    pub aliases: StdMutex<Vec<(String, String)>>,
}

impl FakeChat {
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
    async fn announce_start(
        &self,
        room: &RoomId,
        notice: &crate::protocol::StartNotice,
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
                sent.push((room.to_string(), notice.plain(), txn.to_owned()));
                self.starts.lock().unwrap().push(notice.clone());
                sent.len() - 1
            }
        };
        Ok(format!("$ev-{i}"))
    }
    async fn members(&self, room: &RoomId) -> Result<Vec<Member>> {
        if self
            .unreadable
            .lock()
            .unwrap()
            .iter()
            .any(|r| r == room.as_str())
        {
            anyhow::bail!("matrix down");
        }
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
        if self
            .unremovable
            .lock()
            .unwrap()
            .iter()
            .any(|u| u == user.as_str())
        {
            anyhow::bail!("M_FORBIDDEN");
        }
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
