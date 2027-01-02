//! Match native Copy actions by their verified callback vtables. Labels
//! are localized and several unrelated menus share the same action IDs.

use super::*;
use crate::patches::locate::functions_referencing;

#[path = "context_menu_direct.rs"]
pub(super) mod direct;

const COUNTS: usize = size_of::<[usize; 2]>();
const COPY_LINK: &str = "copy-native-link";
const MEDIA_LINK: &str = "media-viewer-copy-link";

#[derive(Clone, Copy)]
struct Action {
    table: usize,
    size: usize,
    click: usize,
}

fn action(image: &Image, row: usize, item_new: usize) -> Option<Action> {
    let (start, end) = image.function_bounds(row)?;
    if image.callees(row, Callees::CALLS).first() != Some(&item_new) {
        return None;
    }
    // Like the Copy Role ID action, this row constructor stores an Rc
    // callback and a vtable in the action variant of MenuEntry.
    let body: Vec<_> = Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect();
    let mut matches = body.windows(3).filter_map(|part| {
        let [load, save, tag] = part else { return None };
        if load.mnemonic() != Mnemonic::Lea
            || !load.is_ip_rel_memory_operand()
            || save.mnemonic() != Mnemonic::Mov
            || save.op0_kind() != OpKind::Memory
            || save.op1_register() != load.op0_register()
            || save.memory_displacement64() != 24
            || tag.mnemonic() != Mnemonic::Mov
            || tag.memory_base() != save.memory_base()
            || tag.memory_displacement64() != 0
            || tag.op1_kind() != OpKind::Immediate32to64
            || tag.immediate32() != 2
        {
            return None;
        }
        let table = load.ip_rel_memory_address() as usize;
        let click = image.slot(table + 32, Slots::InCode)?;
        if image.read_uint(table + 16, 8)? != 8 || image.slot(table + 40, Slots::InCode)? != click {
            return None;
        }
        Some(Action {
            table,
            click,
            size: image.read_uint(table + 8, 8)?,
        })
    });
    matches.next().filter(|_| matches.next().is_none())
}

#[cfg(test)]
pub(super) struct ChannelTables {
    pub(super) edit_group: usize,
}

/// The verified group Edit vtable, to cross-check the row identity table.
#[cfg(test)]
pub(super) fn channel_tables(image: &Image, item_new: usize, channel: usize, group: usize) -> Option<ChannelTables> {
    channels(image, item_new, channel, group).map(|found| ChannelTables {
        edit_group: found.edit_group,
    })
}

/// The action vtable and capture size a row constructor stores, for the row identity table.
pub(super) fn action_of(image: &Image, row: usize, item_new: usize) -> Option<(usize, usize)> {
    action(image, row, item_new).map(|found| (found.table, found.size))
}

// The first call borrows either the capture itself, or one field of it.
fn borrow(image: &Image, entry: usize) -> Option<(usize, usize)> {
    let (start, end) = image.function_bounds(entry)?;
    flow::walk(image, start, end, |ins, state| {
        let Op::Call(Target::Direct(callee)) = ins.op else {
            return ControlFlow::Continue(());
        };
        let offset = match state.argument(0) {
            Value::Argument(0) => Some(0),
            Value::Offset {
                from: Holder::Argument(0),
                offset,
            } => usize::try_from(offset).ok(),
            _ => None,
        };
        ControlFlow::Break(offset.map(|offset| (callee, offset)))
    })?
}

#[derive(Clone, Copy)]
struct Games([(usize, usize); 2]);

fn games(image: &Image, item_new: usize) -> Option<Games> {
    let mut captures = Vec::new();
    for anchor in image
        .find(b"COPY_ID_GAME")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
    {
        let (_, end) = image.function_bounds(anchor)?;
        let calls = image.branches(anchor, end, Callees::CALLS);
        let [(_, translate), (_, row), ..] = calls.as_slice() else {
            return None;
        };
        let capture = action(image, *row, item_new)?;
        let (formatter, offset) = borrow(image, capture.click)?;
        if !offset.is_multiple_of(8) || offset.checked_add(8)? > capture.size {
            return None;
        }
        captures.push((*translate, formatter, capture.table, offset));
    }
    captures.sort_by_key(|&(_, _, _, offset)| offset);
    let [(translate, formatter, a, 0), (label, write, b, offset)] = captures[..] else {
        return None;
    };
    // The game profile and navigation menu copy the same u64 through
    // the same formatter, once alone and once alongside the view handle.
    (a != b && offset > 0 && translate == label && formatter == write).then_some(Games([(a, 0), (b, offset)]))
}

#[derive(Clone, Copy)]
struct Links {
    viewer: usize,
    message: usize,
    second: usize,
    media: Option<Media>,
}

#[derive(Clone, Copy)]
struct Media {
    table: usize,
    offset: usize,
}

// The full media viewer captures extra view handles alongside the URL.
// Verify that its action clones exactly the String its destructor drops.
fn media(image: &Image, item_new: usize, drop_string: usize) -> Option<Media> {
    let anchor = gpui::anchor(image, MEDIA_LINK.as_bytes()).ok()?;
    let start = image.function_start(anchor)?;
    if !functions_referencing(image, b"COPY_MEDIA_LINK").contains(&start) {
        return None;
    }
    let calls = image.branches(start, anchor, Callees::CALLS);
    let (_, row) = *calls.last()?;
    let capture = action(image, row, item_new)?;
    if !functions_referencing(image, b"discord_desktop_media_viewer::view::Viewer").contains(&capture.click) {
        return None;
    }
    let (start, end) = image.function_bounds(image.slot(capture.table, Slots::InCode)?)?;
    let field = flow::walk(image, start, end, |op, state| {
        if op.op == Op::Jump(Target::Direct(drop_string)) {
            return ControlFlow::Break(state.argument(0));
        }
        ControlFlow::Continue(())
    })?;
    let Value::Offset {
        from: Holder::Argument(0),
        offset,
    } = field
    else {
        return None;
    };
    let offset = usize::try_from(offset).ok()?;
    if !offset.is_multiple_of(align_of::<String>()) || offset.checked_add(size_of::<String>())? > capture.size {
        return None;
    }
    let (start, end) = image.function_bounds(capture.click)?;
    flow::walk(image, start, end, |op, state| {
        if let Op::Call(Target::Direct(clone)) = op.op
            && state.argument(1) == field
            && matches!(state.argument(0), Value::Stack(_))
            && calls.iter().any(|&(_, callee)| callee == clone)
        {
            return ControlFlow::Break(Media {
                table: capture.table,
                offset,
            });
        }
        ControlFlow::Continue(())
    })
}

fn links(image: &Image, message: usize, item_new: usize) -> Option<Links> {
    let labels = functions_referencing(image, b"COPY_IMAGE_LINK");
    let open = functions_referencing(image, b"OPEN_IMAGE_LINK");
    let mut viewer = None;
    let mut chat = None;
    for anchor in image
        .find(COPY_LINK.as_bytes())
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
    {
        let Some((start, _)) = image.function_bounds(anchor) else {
            continue;
        };
        let calls = image.branches(start, anchor, Callees::CALLS);
        let Some(((_, build), before)) = calls.split_last() else {
            continue;
        };
        // Chat clones the selected link for the two fields below between
        // choosing its localized label and constructing the callback.
        if !before
            .iter()
            .rev()
            .take(3)
            .any(|(_, formatter)| labels.contains(formatter) && open.contains(formatter))
        {
            continue;
        }
        if start == message {
            let row = image.callees(*build, Callees::CALLS).pop()?;
            let found = action(image, row, item_new)?;
            if chat.replace(found).is_some() {
                return None;
            }
        } else if let Some(found) = action(image, *build, item_new)
            && found.size == size_of::<String>()
            && viewer.replace(found).is_some()
        {
            return None;
        }
    }
    let viewer = viewer?;
    let chat = chat?;
    let drop_string = unwrap_tail(image, image.slot(viewer.table, Slots::InCode)?);
    let drop_chat = image.slot(chat.table, Slots::InCode)?;
    let (_, handle) = borrow(image, chat.click)?;
    if borrow(image, drop_chat)?.1 != handle || handle >= chat.size {
        return None;
    }
    // Chat owns two copies of the selected URL before its weak view.
    // Both fields must drop as the viewer's single String does.
    let drop_pair = image.callees(drop_chat, Callees::DIRECT).pop()?;
    let drops = image.callees(drop_pair, Callees::DIRECT);
    if drops != [drop_string, drop_string] {
        return None;
    }
    let second = handle.checked_sub(size_of::<String>())?;
    let (start, end) = image.function_bounds(drop_pair)?;
    flow::walk(image, start, end, |ins, state| {
        if ins.op == Op::Jump(Target::Direct(drop_string))
            && state.argument(0)
                == (Value::Offset {
                    from: Holder::Argument(0),
                    offset: second as i64,
                })
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })?;
    Some(Links {
        viewer: viewer.table,
        message: chat.table,
        second,
        media: media(image, item_new, drop_string),
    })
}

// Copy Channel ID and Copy Category ID share a number formatter, but
// have distinct concrete closure types. A group DM also has Edit Group
// when the developer-only Copy ID row is absent.
struct Channels {
    channel: usize,
    category: usize,
    group: usize,
    edit_group: usize,
    leave_group: Option<usize>,
}

fn row_calls(image: &Image, builder: usize, key: &[u8]) -> Option<Vec<(usize, usize)>> {
    let (_, end) = image.function_bounds(builder)?;
    let mut sites = image
        .find(key)
        .into_iter()
        .flat_map(|ptr| image.lea_refs(ptr))
        .filter(|site| (builder..end).contains(site));
    let site = sites.next()?;
    if sites.next().is_some() {
        return None;
    }
    Some(image.branches(site, end, Callees::CALLS))
}

// Both Attach rows borrow their first captured WeakEntity. Their typed
// listeners pass the capture itself to the same upgrade and check that
// the resulting entity is a ChatPaneView before entering the action.
pub(super) fn pane_action(image: &Image, builder: usize, item: usize, key: &[u8]) -> Option<(usize, usize)> {
    let calls = row_calls(image, builder, key)?;
    let [_, (_, wrapper), ..] = calls.as_slice() else {
        return None;
    };
    let mut actions = image
        .callees(*wrapper, Callees::CALLS)
        .into_iter()
        .filter_map(|row| action(image, row, item));
    let capture = actions.next()?;
    if actions.next().is_some() || capture.size < size_of::<[u64; 4]>() {
        return None;
    }
    let (listener, 0) = borrow(image, capture.click)? else {
        return None;
    };
    let (start, end) = image.function_bounds(listener)?;
    let mut pane = false;
    let mut first = None;
    let name = crate::plugin_api::composer::PANE_TYPE;
    flow::walk::<()>(image, start, end, |ins, state| {
        match ins.op {
            Op::Call(Target::Direct(callee)) if first.is_none() => {
                if state.argument(1) != Value::Argument(0) {
                    return ControlFlow::Break(());
                }
                first = Some(callee);
            }
            Op::Address { target, .. } => pane |= image.read(target, name.len()) == Some(name.as_bytes()),
            _ => {}
        }
        ControlFlow::Continue(())
    });
    pane.then_some((capture.table, first?))
}

// Leave Group and Delete Message both apply the same native variant to
// an owned MenuEntry. Verify the setter writes that byte relative to
// either MenuItem location before copying exactly one whole entry.
pub(super) fn danger(image: &Image, group: usize, search: usize, stride: usize) -> Option<(usize, u8)> {
    let variant = |builder, key: &[u8]| {
        let calls = row_calls(image, builder, key)?;
        let [(_, translate), (row, _), (call, setter), ..] = calls.as_slice() else {
            return None;
        };
        let code = image.read(*row, *call - *row)?;
        let arg = Decoder::with_ip(64, code, *row as u64, DecoderOptions::NONE)
            .into_iter()
            .last()?;
        (arg.mnemonic() == Mnemonic::Mov && arg.op0_register() == Register::R8L && arg.op1_kind() == OpKind::Immediate8)
            .then(|| (*translate, *setter, arg.immediate8()))
    };
    let leave = variant(group, b"LEAVE_GROUP_DM")?;
    if leave != variant(search, b"DELETE_MESSAGE")? {
        return None;
    }
    let (_, setter, value) = leave;
    let (start, end) = image.function_bounds(setter)?;
    let mut offsets = [false; 2];
    let mut field = None;
    for i in Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE) {
        if i.mnemonic() != Mnemonic::Mov {
            continue;
        }
        if i.op0_register() == Register::EAX && i.op1_kind() == OpKind::Immediate32 {
            offsets[0] |= i.immediate32() as usize == ITEM_OFFSET;
            offsets[1] |= i.immediate32() as usize == SUBMENU_ITEM_OFFSET;
        } else if i.op0_kind() == OpKind::Memory
            && i.memory_base() == Register::RDX
            && i.memory_index() == Register::RAX
            && i.memory_index_scale() == 1
            && i.op1_register() == Register::R8L
            && offsets == [true, true]
        {
            field = Some(i.memory_displacement64() as usize);
        } else if i.op0_register() == Register::R8D
            && i.op1_kind() == OpKind::Immediate32
            && i.immediate32() as usize == stride
        {
            let size = stride.checked_sub(SUBMENU_ITEM_OFFSET)?;
            let tail = size.checked_sub(16)?..size;
            return field.filter(|at| tail.contains(at)).map(|at| (at, value));
        }
    }
    None
}

fn channels(image: &Image, item_new: usize, channel: usize, group: usize) -> Option<Channels> {
    let row = |builder: usize, key: &[u8]| {
        let calls = row_calls(image, builder, key)?;
        let [(_, translate), (site, constructor), ..] = calls.as_slice() else {
            return None;
        };
        let found = action(image, *constructor, item_new)?;
        (found.size == size_of::<u64>()).then_some((*translate, found, *site))
    };
    let (translate, chat, _) = row(channel, b"COPY_ID_CHANNEL")?;
    let (category_label, category, _) = row(channel, b"COPY_ID_CATEGORY")?;
    let (group_label, copy, _) = row(group, b"COPY_ID_CHANNEL")?;
    let (edit_label, edit, _) = row(group, b"EDIT_GDM")?;
    let (formatter, 0) = borrow(image, chat.click)? else {
        return None;
    };
    if [category_label, group_label, edit_label]
        .iter()
        .any(|&f| f != translate)
        || [category, copy]
            .iter()
            .any(|a| borrow(image, a.click) != Some((formatter, 0)))
        || chat.table == category.table
        || copy.table == edit.table
        || [copy.table, edit.table]
            .iter()
            .any(|t| [chat.table, category.table].contains(t))
    {
        return None;
    }
    // Leave Group is present even when Edit is unavailable and developer
    // mode hides Copy ID. Its constructor takes the same group ID directly.
    let leave_group = row(group, b"LEAVE_GROUP_DM").and_then(|(label, leave, site)| {
        if label != translate
            || [chat, category, copy, edit]
                .iter()
                .any(|other| other.table == leave.table)
        {
            return None;
        }
        let (_, end) = image.function_bounds(group)?;
        flow::walk(image, group, end, |ins, state| {
            if ins.at == site {
                return ControlFlow::Break(state.argument(4) == Value::Argument(1));
            }
            ControlFlow::Continue(())
        })?
        .then_some(leave.table)
    });
    Some(Channels {
        channel: chat.table,
        category: category.table,
        group: copy.table,
        edit_group: edit.table,
        leave_group,
    })
}

impl Channels {
    fn target(&self, table: usize) -> Option<&'static str> {
        if table == self.channel {
            Some("channel-context")
        } else if table == self.category {
            Some("channel-category-context")
        } else if table == self.group || table == self.edit_group || Some(table) == self.leave_group {
            Some("gdm-context")
        } else {
            None
        }
    }
}

static CHANNELS: std::sync::OnceLock<Channels> = std::sync::OnceLock::new();

// Phoenix leaves this particular item's ID empty. Give only the patch
// projection its semantic anchor. The native entry and label stay intact.
pub(super) fn group_anchor(entry: &MenuEntry) -> Option<String> {
    leave_id(entry, CHANNELS.get()?.leave_group?)
}

fn leave_id(entry: &MenuEntry, leave: usize) -> Option<String> {
    (entry.0[..8] == 2usize.to_ne_bytes() && entry.0[24..32] == leave.to_ne_bytes()).then(|| "leave".to_owned())
}

pub(super) fn install_channels(image: &Image, item: usize, channel: usize, group: usize) -> Option<()> {
    CHANNELS.set(channels(image, item, channel, group)?).ok()
}

static GAMES: std::sync::OnceLock<Games> = std::sync::OnceLock::new();
static LINKS: std::sync::OnceLock<Links> = std::sync::OnceLock::new();

pub(super) fn install(image: &Image, message: usize, item_new: usize, status: &mut Vec<String>) {
    if let Some(found) = links(image, message, item_new) {
        if found.media.is_none() {
            status.push("media viewer action unavailable".into());
        }
        let _ = LINKS.set(found);
    } else {
        status.push("selected link actions unavailable".into());
    }
    if let Some(found) = games(image, item_new) {
        let _ = GAMES.set(found);
    } else {
        status.push("game profile actions unavailable".into());
    }
}

type Subject = (&'static str, u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asset {
    channel: u64,
    subject: Subject,
}

fn snowflake(raw: &str) -> Option<u64> {
    if raw.starts_with('0') || !raw.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok().filter(|&id| extensions::is_snowflake(id))
}

fn asset(link: &str) -> Option<Asset> {
    let link = link.strip_prefix("https://")?;
    let (host, path) = link.split_once('/')?;
    if !matches!(host, "cdn.discordapp.com" | "media.discordapp.net") {
        return None;
    }
    let mut parts = path.split(['?', '#']).next()?.split('/');
    let kind = parts.next()?;
    let id = parts.next()?;
    let target = match kind {
        "attachments" | "ephemeral-attachments" => {
            let channel = snowflake(id)?;
            let file = snowflake(parts.next()?)?;
            let name = parts.next()?;
            if matches!(name, "" | "." | "..") || name.contains('\\') {
                return None;
            }
            Asset {
                channel,
                subject: ("attachmentId", file),
            }
        }
        "emojis" | "stickers" => {
            let (raw, ext) = id.split_once('.')?;
            if !matches!(ext, "webp" | "png" | "gif") && (kind != "stickers" || ext != "json") {
                return None;
            }
            let field = if kind == "emojis" { "emojiId" } else { "stickerId" };
            Asset {
                channel: 0,
                subject: (field, snowflake(raw)?),
            }
        }
        _ => return None,
    };
    parts.next().is_none().then_some(target)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selected {
    Game(u64),
    Channel(&'static str, u64),
    Direct(u64),
    Profile(u64),
    Conflict,
    Image(Asset, bool),
}

impl Selected {
    fn context(self, profile: Option<u64>) -> Option<NativeSubject> {
        match self {
            Self::Direct(channel_id) => {
                if !extensions::is_snowflake(channel_id)
                    || profile
                        .and_then(crate::api::state::dm_channel_id)
                        .is_some_and(|id| id != channel_id)
                {
                    return None;
                }
                Some(NativeSubject {
                    target: "user-context",
                    ctx: extensions::LiveUiContext {
                        channel_id,
                        user_id: profile.unwrap_or_default(),
                        ..Default::default()
                    },
                    id: ("channelId", channel_id),
                })
            }
            Self::Profile(_) | Self::Conflict => None,
            Self::Channel(target, id) => {
                let ctx = menu_context(target);
                (ctx.channel_id == id).then_some(NativeSubject {
                    target,
                    ctx,
                    id: ("channelId", id),
                })
            }
            Self::Game(id) => Some(NativeSubject {
                target: "activity-context",
                ctx: extensions::LiveUiContext::default(),
                id: ("gameId", id),
            }),
            Self::Image(image, false) => Some(NativeSubject {
                target: "image-context",
                ctx: extensions::LiveUiContext {
                    channel_id: image.channel,
                    guild_id: crate::api::state::channel_guild_id(image.channel).unwrap_or_default(),
                    ..Default::default()
                },
                id: image.subject,
            }),
            Self::Image(image, true) => {
                let ctx = extensions::message_context();
                if ctx.message_id == 0 || ctx.channel_id == 0 {
                    return None;
                }
                if image.subject.0 == "attachmentId" {
                    // Pasting a CDN link in an unrelated message does not
                    // make that message the owner of the attachment.
                    let message =
                        crate::api::state::query("message", &ctx.channel_id.to_string(), &ctx.message_id.to_string());
                    if !attached(&message, image.subject.1) {
                        return None;
                    }
                }
                Some(NativeSubject {
                    target: "message",
                    ctx,
                    id: image.subject,
                })
            }
        }
    }
}

fn attached(message: &serde_json::Value, id: u64) -> bool {
    let source = message["message_snapshots"][0].get("message").unwrap_or(message);
    source["attachments"].as_array().is_some_and(|files| {
        files
            .iter()
            .any(|item| item["id"].as_str().and_then(snowflake) == Some(id))
    })
}

unsafe fn selection(
    row: *const u8,
    channels: Option<&Channels>,
    games: Option<&Games>,
    links: Option<&Links>,
    direct: Option<&direct::Actions>,
) -> Option<Selected> {
    // SAFETY: MenuEntry::Action holds the Rc and its vtable at words 2 and 3.
    let row = row.cast::<usize>();
    if unsafe { row.read_unaligned() } != 2 {
        return None;
    }
    let [rc, table] = unsafe { row.add(2).cast::<[usize; 2]>().read_unaligned() };
    if !crate::utils::sys::is_plausible_ptr(rc) || !rc.is_multiple_of(align_of::<usize>()) {
        return None;
    }
    if let Some(actions) = direct.filter(|actions| actions.owns(table)) {
        // SAFETY: the borrowed entry has the verified user action vtable.
        return unsafe { actions.select(row.cast(), rc) };
    }
    if let Some(target) = channels.and_then(|c| c.target(table)) {
        // SAFETY: the verified closure captures one channel ID after the Rc counts.
        let id = unsafe { ((rc + COUNTS) as *const u64).read() };
        return extensions::is_snowflake(id).then_some(Selected::Channel(target, id));
    }
    if let Some(&(_, field)) = games.and_then(|games| games.0.iter().find(|(vt, _)| *vt == table)) {
        // SAFETY: the matched callback passes this field to the number formatter.
        let id = unsafe { ((rc + COUNTS + field) as *const u64).read() };
        return extensions::is_snowflake(id).then_some(Selected::Game(id));
    }
    let links = links?;
    let chat = table == links.message;
    let (action, offset) = if chat || table == links.viewer {
        (COPY_LINK, 0)
    } else {
        let media = links.media.filter(|media| table == media.table)?;
        (MEDIA_LINK, media.offset)
    };
    let field = unsafe { row.cast::<u8>().add(ITEM_OFFSET + ITEM_ID_OFFSET) };
    if unsafe { SharedString::bytes_at(field, action.len()) }.ok()? != action.as_bytes() {
        return None;
    }
    // SAFETY: the vtable check establishes each live String after
    // the two Rc counts. Return only the selected IDs, never the URL.
    let link = (rc + COUNTS + offset + size_of::<usize>()) as *const usize;
    let raw = unsafe { read_string(link, 4096)? };
    if chat && unsafe { read_string(link.byte_add(links.second), 4096)? } != raw {
        return None;
    }
    Some(Selected::Image(asset(&raw)?, chat))
}

pub(super) struct ConflictingTargets;

// Unrecognized rows can belong to a different menu. A verified callback
// contradicting another callback or the builder's channel must never be
// reinterpreted using display text and the last recorded menu source.
fn resolve(captures: impl Iterator<Item = Selected>) -> Result<Option<NativeSubject>, ConflictingTargets> {
    let mut profile = None;
    let mut found = None;
    for capture in captures {
        // Profile also occurs outside DMs. Only the Close DM action
        // identifies this as a direct conversation.
        if let Selected::Profile(user) = capture {
            if !extensions::is_snowflake(user) || profile.replace(user).is_some_and(|old| old != user) {
                return Err(ConflictingTargets);
            }
        } else if capture == Selected::Conflict || found.replace(capture).is_some_and(|old| old != capture) {
            return Err(ConflictingTargets);
        }
    }
    let Some(first) = found else { return Ok(None) };
    let subject = first.context(profile);
    if matches!(first, Selected::Channel(..) | Selected::Direct(_)) && subject.is_none() {
        return Err(ConflictingTargets);
    }
    Ok(subject)
}

pub(super) unsafe fn selected(
    entries: *const u8,
    len: usize,
    stride: usize,
) -> Result<Option<NativeSubject>, ConflictingTargets> {
    let games = GAMES.get();
    let links = LINKS.get();
    let channels = CHANNELS.get();
    let direct = direct::actions();
    if channels.is_none() && games.is_none() && links.is_none() && direct.is_none() {
        return Ok(None);
    }
    resolve((0..len).filter_map(|i| {
        // SAFETY: the menu transformation verified this complete slice.
        unsafe { selection(entries.add(i * stride), channels, games, links, direct) }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANNEL: u64 = 222222222222222222;
    const ID: u64 = 444444444444444444;

    #[test]
    fn native_menu_targets_share_the_delete_and_leave_variant() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let [message, _, _, group, _] = locate_builders(&image);
        let (_, _, stride) = locate_rows_x86(&image, message.1.unwrap()).unwrap();
        let (search, _) = locate_search_menu(&image, stride).unwrap();
        let group = group.1.unwrap();
        let (offset, variant) = danger(&image, group, search, stride).unwrap();
        assert!(danger(&image, group, search, stride + 8).is_none());
        assert!(danger(&image, search, group, stride).is_none());
        let mut pins = crate::utils::pins::Pins::open(&image, "menu_danger");
        pins.pin("offset", crate::utils::pins::Offset(offset));
        pins.pin("variant", crate::utils::pins::Byte(variant));
    }

    #[test]
    fn native_menu_targets_locate_game_and_copy_link_actions() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let [message, _, channel, group, _] = locate_builders(&image);
        let message = message.1.unwrap();
        let (_, item_new, _) = locate_rows_x86(&image, message).unwrap();
        let Games([(profile, first), (more, second)]) = games(&image, item_new).expect("Copy Game ID actions");
        let found = links(&image, message, item_new).expect("message and viewer Copy Link actions");
        let mut pins = crate::utils::pins::Pins::open(&image, "menu_targets");
        let conversations =
            channels(&image, item_new, channel.1.unwrap(), group.1.unwrap()).expect("channel callbacks");
        pins.address("channel.copy", conversations.channel);
        pins.address("channel.category", conversations.category);
        pins.address("channel.group", conversations.group);
        pins.address("channel.edit_group", conversations.edit_group);
        pins.address("game.profile", profile);
        pins.address("game.more", more);
        pins.pin("game.profile_offset", crate::utils::pins::Offset(first));
        pins.pin("game.more_offset", crate::utils::pins::Offset(second));
        pins.address("links.viewer", found.viewer);
        pins.address("links.message", found.message);
        pins.pin("links.second_offset", crate::utils::pins::Offset(found.second));
        let media = found.media.expect("full media viewer action");
        pins.address("links.media", media.table);
        pins.pin("links.media_offset", crate::utils::pins::Offset(media.offset));
    }

    #[test]
    fn native_menu_targets_require_an_exact_discord_asset_path() {
        for (path, field) in [
            ("emojis/444444444444444444.webp?size=80", "emojiId"),
            ("emojis/444444444444444444.gif#animated", "emojiId"),
            ("stickers/444444444444444444.json", "stickerId"),
        ] {
            let target = asset(&format!("https://cdn.discordapp.com/{path}")).unwrap();
            assert_eq!(
                target,
                Asset {
                    channel: 0,
                    subject: (field, ID)
                }
            );
        }
        for url in [
            "https://media.discordapp.net/attachments/222222222222222222/444444444444444444/file.webp?width=20",
            "https://cdn.discordapp.com/ephemeral-attachments/222222222222222222/444444444444444444/file.webp",
        ] {
            assert_eq!(
                asset(url),
                Some(Asset {
                    channel: CHANNEL,
                    subject: ("attachmentId", ID)
                })
            );
        }
        for url in [
            "http://cdn.discordapp.com/emojis/444444444444444444.gif",
            "https://cdn.discordapp.com.example.org/emojis/444444444444444444.png",
            "https://cdn.discordapp.com/emojis/444444444444444444.json",
            "https://cdn.discordapp.com/emojis/0444444444444444444.gif",
            "https://cdn.discordapp.com/emojis/444444444444444444.png/file",
            "https://cdn.discordapp.com/attachments/222222222222222222/444444444444444444/",
            "https://media.discordapp.net/attachments/333/444444444444444444/file.png",
            "https://media.discordapp.net/external/0/https/cdn.discordapp.com/emojis/444444444444444444.png",
        ] {
            assert_eq!(asset(url), None);
        }
    }

    #[test]
    fn native_menu_targets_do_not_guess_the_first_or_only_attachment() {
        let files = json!([{"id":CHANNEL.to_string()},{"id":ID.to_string()}]);
        let message = json!({"attachments":files});
        assert!(attached(&message, ID));
        let forwarded = json!({"message_snapshots":[{"message":message}]});
        assert!(attached(&forwarded, ID));
        assert!(!attached(&json!({"attachments":[{"id":CHANNEL.to_string()}]}), ID));
        assert!(!attached(&serde_json::Value::Null, ID));
    }

    #[test]
    fn native_menu_targets_reject_conflicting_channel_captures_but_keep_unknown_menus() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let group = Selected::Channel("gdm-context", CHANNEL);
        let other = Selected::Channel("gdm-context", ID);
        let category = Selected::Channel("channel-category-context", CHANNEL);
        *MENU_SOURCE.lock().unwrap() = Some(MenuSource::GroupDm(CHANNEL));
        assert!(matches!(resolve(std::iter::empty()), Ok(None)));
        assert!(resolve([group, other].into_iter()).is_err());
        assert!(resolve([group, category].into_iter()).is_err());
        assert!(resolve(std::iter::once(other)).is_err());
        let Ok(Some(subject)) = resolve([group, group].into_iter()) else {
            panic!("two native callbacks for one group should agree");
        };
        assert_eq!(subject.target, "gdm-context");
        assert_eq!(subject.ctx.channel_id, CHANNEL);
        *MENU_SOURCE.lock().unwrap() = None;
        assert!(resolve(std::iter::once(group)).is_err());
    }

    #[test]
    fn native_menu_targets_give_leave_group_a_stable_anchor_without_rewriting_the_row() {
        for label in ["Leave Group", "Quitter le groupe"] {
            let mut entry = MenuEntry([0; ENTRY_LIMIT]);
            entry.0[..8].copy_from_slice(&2usize.to_ne_bytes());
            entry.0[24..32].copy_from_slice(&21usize.to_ne_bytes());
            let at = ITEM_OFFSET + ITEM_LABEL_OFFSET;
            entry.0[at] = label.len() as u8;
            entry.0[at + 1..at + 1 + label.len()].copy_from_slice(label.as_bytes());
            let original = entry.0;
            assert_eq!(leave_id(&entry, 21).as_deref(), Some("leave"));
            assert_eq!(leave_id(&entry, 20), None);
            assert_eq!(entry.0, original);
            entry.0[0] = 3;
            assert_eq!(leave_id(&entry, 21), None);
        }
    }

    #[test]
    fn native_menu_targets_match_both_action_identity_and_capture() {
        let channels = Channels {
            channel: 17,
            category: 18,
            group: 19,
            edit_group: 20,
            leave_group: Some(21),
        };
        let games = Games([(11, 0), (12, 8)]);
        let links = Links {
            viewer: 13,
            message: 14,
            second: 32,
            media: Some(Media { table: 16, offset: 16 }),
        };
        let select = |table: usize, data: &[usize], id: &str| {
            let mut row = MenuEntry([0; ENTRY_LIMIT]);
            row.0[..8].copy_from_slice(&2usize.to_ne_bytes());
            row.0[16..24].copy_from_slice(&(data.as_ptr() as usize).to_ne_bytes());
            row.0[24..32].copy_from_slice(&table.to_ne_bytes());
            let at = ITEM_OFFSET + ITEM_ID_OFFSET;
            row.0[at] = id.len() as u8;
            row.0[at + 1..at + 1 + id.len()].copy_from_slice(id.as_bytes());
            // SAFETY: synthetic row and retained data stay live for this call.
            unsafe { selection(row.0.as_ptr(), Some(&channels), Some(&games), Some(&links), None) }
        };
        let channel = [1, 1, CHANNEL as usize];
        for (table, target) in [
            (17, "channel-context"),
            (18, "channel-category-context"),
            (19, "gdm-context"),
            (20, "gdm-context"),
            (21, "gdm-context"),
        ] {
            assert_eq!(select(table, &channel, ""), Some(Selected::Channel(target, CHANNEL)));
            assert_eq!(select(table, &[1, 1, 0], ""), None);
        }
        let game = [1, 1, 0, ID as usize];
        assert_eq!(select(11, &game, "copy"), None);
        let selected = select(12, &game, "copy").unwrap();
        assert_eq!(selected, Selected::Game(ID));
        let subject = selected.context(None).unwrap();
        assert_eq!(subject.id, ("gameId", ID));
        assert_eq!(subject.ctx.user_id, 0);
        let url = "https://cdn.discordapp.com/emojis/444444444444444444.gif";
        let ptr = url.as_ptr() as usize;
        let len = url.len();
        let mut link = [1, 1, len, ptr, len, 0, len, ptr, len];
        let emoji = asset(url).unwrap();
        assert_eq!(select(14, &link, COPY_LINK), Some(Selected::Image(emoji, true)));
        assert_eq!(select(14, &link, "open-native-link"), None);
        assert_eq!(select(15, &link, COPY_LINK), None);
        link[8] -= 1;
        assert_eq!(select(14, &link, COPY_LINK), None);
        assert_eq!(select(13, &link, COPY_LINK), Some(Selected::Image(emoji, false)));
        let media = [1, 1, 0, 0, len, ptr, len];
        assert_eq!(select(16, &media, COPY_LINK), None);
        assert_eq!(select(16, &media, MEDIA_LINK), Some(Selected::Image(emoji, false)));
        assert_eq!(select(13, &link, MEDIA_LINK), None);
    }
}
