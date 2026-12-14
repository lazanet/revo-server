//! PES6's mail, on the packets its own client builds and reads.
//!
//! An inbox answered with `0x4781` and `0x4783` reaches nothing: the PES6
//! client routes neither. Everything
//! here is READ from a dump of the running client
//! (`corpus/pes6/reference/message-table.txt`; addresses are virtual
//! addresses in that dump) unless it says otherwise.
//!
//! | Request | Sender | Body | Reply |
//! |-|-|-|-|
//! | `0x4700` send | `0xb6aec0` | u32, 512 bytes of text, u32 | `0x4702`, one u32 status (`0xb6af50`) |
//! | `0x4780` list | `0xb6afa0` | none | `0x4782` status (`0xb6aff0`), `0x4784` per mail (`0xb6b050`), `0x4786` (no parser) |
//! | `0x4790` | `0xb6b170` | u32 mail id, u8 | `0x4791`, one u32 status (`0xb6b1e0`) |
//! | `0x47a0` | `0xb6b230` | u32 mail id, u8, u32 | `0x47a1`, one u32 status (`0xb6b2c0`) |
//!
//! One `0x4780` lists both of the client's folders: the inbox screen and the
//! outbox screen both send it, and a record with flag bit `0x400` is filed in
//! the outbox (see [`SENT_FLAG`]). `0x4790` comes from the inbox screen only,
//! with the u8 1, the first time a mail is opened (`0xadd330` sets the
//! screen's flag to 1 and calls `0xa8b4f0`, which reads the inbox record and
//! sends). `0x47a0`'s u8 says which folder: `0xa8b5e0` reads the inbox record
//! (count at `+0x141e4`, records from `+0x4`) and sends 1, `0xa8b0a0` reads the
//! outbox record (count at `+0x141e8`, records from 25 records in) and sends 0;
//! its u32 is the record's second field, the other party.
//!
//! The client also routes a bodyless `0x4704` (`0xb663b0` returns the id
//! without parsing anything). What it means is not read, so nothing sends it;
//! a mail sent to a player who is online reaches them the next time they list
//! their inbox.

use crate::ids;
use crate::write_padded;

/// Bytes of text a mail carries: the sender writes exactly this many
/// (`push $0x200` before the byte writer at `0xb6af06`) and the list record
/// reads the same width (`0xb6b113`).
pub const TEXT_LEN: usize = 512;

/// Width of the sender's name in a list record (`push $0x30`, `0xb6b107`).
pub const NAME_LEN: usize = 48;

/// Width of the date string in a list record (`push $0x13`, `0xb6b122`).
pub const DATE_LEN: usize = 19;

/// Bytes in one `0x4784` record: u32, u32, name, text, date, u32, u8, u32.
pub const RECORD_LEN: usize = 4 + 4 + NAME_LEN + TEXT_LEN + DATE_LEN + 4 + 1 + 4;

/// Records the client keeps in the list a mail with no flags goes to.
///
/// READ: the client copies each record into a store whose first list starts at
/// `+0x4` and whose second (records with flag `0x400`, `0xa8b215`) starts at
/// `+0xa0f4`, which is `4 + 25 * 0x670`. Sending more than 25 would run the
/// first list into the second. The newest are kept.
pub const MAX_LISTED: usize = 25;

/// A send request: the recipient and the text.
///
/// The first u32 is the recipient's profile id (INFERRED: the only value a send
/// needs that the server cannot know, and the shape the key-value era's own
/// mail addresses by). The trailing u32 is written from a third argument of
/// the sender whose meaning is not read; it is not used.
pub fn parse_send(body: &[u8]) -> Option<(i32, String)> {
    if body.len() < 4 + TEXT_LEN {
        return None;
    }
    let to = i32::from_be_bytes(body[..4].try_into().ok()?);
    Some((to, crate::read_cstr(&body[4..4 + TEXT_LEN], 0)))
}

/// One `0x4784` record.
///
/// Field order and widths are READ (`0xb6b050`). Meanings:
///
/// - mail id: READ, it is the key `0x4790` and `0x47a0` send back (`0xa8b000`
///   returns it, `0xa8b4f0` sends it).
/// - sender's profile id: INFERRED, the second u32 `0x47a0` sends back.
/// - sender's name: INFERRED, the string the list's getter returns
///   (`0xa8b020` reads `+0x10`).
/// - date text: CHOSEN, `YYYY/MM/DD HH:MM:SS` in UTC. The client formats its
///   own date from the last u32 (`0xa8a7ca`), so this string is not what it
///   shows.
/// - flags: READ that bit `0x400` files the record in the client's second
///   list; zero for an ordinary mail.
/// - the u8: READ that the client keeps `byte == 1` as a per-mail flag, the
///   same flag `0x4790` sets, and `0x4790` is sent with 1 when a mail is first
///   opened (`0xadd35d` on PES6, `profile_pes5::MAIL_READ` on PES5), so 1 is
///   "opened". A received mail carries `Mail::read`.
/// - time: the client adds a global that reads zero in the dump to it and
///   splits the sum with the C runtime's time conversion (`0xa8a7cf` to
///   `0xa8a7f3`), so it is Unix seconds (INFERRED).
pub fn record(mail: &pes_world::model::Mail) -> Vec<u8> {
    record_named(mail, NAME_LEN)
}

/// One `0x4784` record with the sender's name `name_len` bytes wide, the one
/// field PES5 and PES6 lay out differently.
pub fn record_named(mail: &pes_world::model::Mail, name_len: usize) -> Vec<u8> {
    record_with(mail, name_len, false)
}

/// The flag bit that files a record in the client's second list (READ for
/// PES6, see [`record`]; for PES5 `0x4a8858` tests bit 10 of the record's
/// u32 and files a set bit in the outbox).
pub const SENT_FLAG: u32 = 0x400;

/// One record, as received or, with `sent`, as sent: a sent record carries
/// [`SENT_FLAG`] and names the recipient where a received one names the
/// sender (INFERRED for PES5: the outbox's delete sends back the record's
/// second u32 as the other party, `0x477de1`, and its screen heads the name
/// "To").
fn record_with(mail: &pes_world::model::Mail, name_len: usize, sent: bool) -> Vec<u8> {
    record_flagged(mail, name_len, sent, false)
}

/// [`record_with`] with the u8 set to 1 when `read`.
fn record_flagged(
    mail: &pes_world::model::Mail,
    name_len: usize,
    sent: bool,
    read: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(RECORD_LEN - NAME_LEN + name_len);
    out.extend_from_slice(&mail.id.0.to_be_bytes());
    let (other, name) = if sent {
        (mail.to, &mail.to_name)
    } else {
        (mail.from, &mail.from_name)
    };
    out.extend_from_slice(&other.0.to_be_bytes());
    write_padded(&mut out, name.as_str(), name_len);
    let text = if mail.subject.is_empty() {
        mail.body.clone()
    } else {
        format!("{}\n{}", mail.subject, mail.body)
    };
    write_padded(&mut out, &text, TEXT_LEN);
    let sent_at = i64::try_from(mail.sent_at).unwrap_or(i64::MAX);
    write_padded(&mut out, &crate::pes5::match_date(sent_at), DATE_LEN);
    out.extend_from_slice(&(if sent { SENT_FLAG } else { 0 }).to_be_bytes());
    out.push(u8::from(read));
    out.extend_from_slice(&(mail.sent_at.min(u64::from(u32::MAX)) as u32).to_be_bytes());
    out
}

/// The whole list: a status, the newest [`MAX_LISTED`] records, the end
/// marker.
pub fn write_list(out: &mut pes_runtime::PacketBuf, mails: &[pes_world::model::Mail]) {
    write_list_with(out, mails, NAME_LEN, MAX_LISTED)
}

/// [`write_list`] with a dialect's name width and record count.
pub fn write_list_with(
    out: &mut pes_runtime::PacketBuf,
    mails: &[pes_world::model::Mail],
    name_len: usize,
    max: usize,
) {
    out.push(ids::MAIL_LIST_BEGIN, &crate::status_body(crate::STATUS_OK));
    // The World lists newest first.
    for mail in mails.iter().take(max) {
        out.push(ids::MAIL_LIST_RECORD, &record_named(mail, name_len));
    }
    out.push(ids::MAIL_LIST_END, &[]);
}

/// PES5's mail, READ from `pes5.exe`: the same requests, replies and record
/// as PES6's with a narrower name.
///
/// | Request | Sender | Body | Reply |
/// |-|-|-|-|
/// | `0x4700` send | `0x83aad0` | u32, 512 bytes of text, i32 | `0x4702`, one u32 status (`0x83ab60`) |
/// | `0x4780` list | `0x83abb0` | none | `0x4782` status (`0x83ac00`), `0x4784` per mail (`0x83ac60`), `0x4786` (no parser) |
pub mod pes5 {
    /// Width of the sender's name in a `0x4784` record (`push $0x10` before
    /// the byte reader at `0x83ad20`).
    pub const NAME_LEN: usize = 16;

    /// Records the client keeps: `0x83ac60` stores each into a ring of 50
    /// slots of `0x23c` bytes (the index byte wraps at `0x32`), so a 51st
    /// overwrites the first.
    pub const MAX_LISTED: usize = 50;

    /// Records each of the two folders takes: READ, `0x4a8810` files the
    /// ring into an inbox and an outbox of 25 records of `0x654` bytes each,
    /// counting each without a bound, so a 26th received mail would land in
    /// the outbox's first slot. The newest 25 of each are sent.
    pub const MAX_PER_FOLDER: usize = 25;

    /// Bytes in one record: i32, i32, name, text, date, u32, u8, i32.
    pub const RECORD_LEN: usize = 4 + 4 + NAME_LEN + super::TEXT_LEN + super::DATE_LEN + 4 + 1 + 4;

    pub fn write_list(out: &mut pes_runtime::PacketBuf, mails: &[pes_world::model::Mail]) {
        super::write_list_with(out, mails, NAME_LEN, MAX_PER_FOLDER)
    }

    /// [`super::write_received`] with PES5's name width. One request lists
    /// both folders (the inbox and outbox screens both send `0x4780`, seen on
    /// a retail client 2026-10-06).
    pub fn write_received(out: &mut pes_runtime::PacketBuf, mails: &[pes_world::model::Mail]) {
        super::write_received(out, mails, NAME_LEN, MAX_PER_FOLDER)
    }

    /// [`super::write_sent`] with PES5's name width.
    pub fn write_sent(out: &mut pes_runtime::PacketBuf, mails: &[pes_world::model::Mail]) {
        super::write_sent(out, mails, NAME_LEN, MAX_PER_FOLDER)
    }
}

/// The first half of one `0x4780` answer: the status and the received mail,
/// each carrying whether it has been opened. The sent half follows from
/// [`write_sent`], which ends the list.
pub fn write_received(
    out: &mut pes_runtime::PacketBuf,
    mails: &[pes_world::model::Mail],
    name_len: usize,
    max: usize,
) {
    out.push(ids::MAIL_LIST_BEGIN, &crate::status_body(crate::STATUS_OK));
    for mail in mails.iter().take(max) {
        out.push(
            ids::MAIL_LIST_RECORD,
            &record_flagged(mail, name_len, false, mail.read),
        );
    }
}

/// The second half: the sent mail, flagged for the outbox, and the end.
pub fn write_sent(
    out: &mut pes_runtime::PacketBuf,
    mails: &[pes_world::model::Mail],
    name_len: usize,
    max: usize,
) {
    for mail in mails.iter().take(max) {
        out.push(ids::MAIL_LIST_RECORD, &record_with(mail, name_len, true));
    }
    out.push(ids::MAIL_LIST_END, &[]);
}

/// The mail a `0x4790` or `0x47a0` names: the first u32 of either body, the
/// record's first field. Both bodies are at least five bytes.
pub fn named_mail(body: &[u8]) -> Option<pes_world::ids::MailId> {
    (body.len() >= 5)
        .then(|| pes_world::ids::MailId(i32::from_be_bytes([body[0], body[1], body[2], body[3]])))
}

/// The folder a `0x47a0` deletes from: its u8 is 1 from the inbox screen and
/// 0 from the outbox (READ for PES6 in the module header; for PES5 the
/// senders `0x4798e0` and `0x477de1`).
pub fn deleted_from(body: &[u8]) -> pes_world::model::MailFolder {
    if body.get(4) == Some(&1) {
        pes_world::model::MailFolder::Inbox
    } else {
        pes_world::model::MailFolder::Sent
    }
}

/// A refused list: the status the client reads, then the end marker.
pub fn write_refused_list(out: &mut pes_runtime::PacketBuf, code: i32) {
    out.push(ids::MAIL_LIST_BEGIN, &crate::status_body(code));
    out.push(ids::MAIL_LIST_END, &[]);
}

/// Seconds since the Unix epoch, for stamping a mail as it is sent.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
