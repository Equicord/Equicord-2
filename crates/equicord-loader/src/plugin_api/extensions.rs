// Unified generic UI extension points registry matching original Equicord's
// @api/ContextMenu, @api/MessageDecorations, @api/MessageAccessories,
// @api/MessagePopover, @api/ChatButtons, @api/UserArea, @api/HeaderBar,
// @api/MemberListDecorators, @api/ServerList, @api/NicknameIcons, and
// @api/ProfileSections. Zero plugin-specific code in Rust: every slot stores
// generic declarative metadata / UiNode descriptors owned by a plugin and
// automatically cleaned up on stop/reload.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};

use serde_json::{Value, json};

static LAST_PROFILE_USER_ID: AtomicU64 = AtomicU64::new(0);
static MESSAGE_TARGET: Mutex<(u64, u64)> = Mutex::new((0, 0));
static LAST_CHANNEL_ID: AtomicU64 = AtomicU64::new(0);
static LAST_GUILD_ID: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn is_snowflake(id: u64) -> bool {
    id >= (1u64 << 50) && id != u64::MAX
}

pub fn record_profile_user(user_id: u64) {
    if is_snowflake(user_id) {
        LAST_PROFILE_USER_ID.store(user_id, Ordering::Relaxed);
    }
}

pub fn record_active_channel(channel_id: u64) {
    if is_snowflake(channel_id) {
        if LAST_CHANNEL_ID.swap(channel_id, Ordering::Relaxed) != channel_id {
            #[cfg(all(windows, target_arch = "x86_64"))]
            crate::bridge::shortcuts::navigated();
            record_hovered_message(0, 0);
        }
        match crate::api::state::channel_guild_id(channel_id) {
            Some(gid) if is_snowflake(gid) => LAST_GUILD_ID.store(gid, Ordering::Relaxed),
            _ => LAST_GUILD_ID.store(0, Ordering::Relaxed),
        }
        crate::api::state::hydrate_channel_async(channel_id);
    }
}

pub fn clear_active_channel() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    crate::bridge::shortcuts::navigated();
    LAST_CHANNEL_ID.store(0, Ordering::Relaxed);
    LAST_GUILD_ID.store(0, Ordering::Relaxed);
    record_hovered_message(0, 0);
}

#[allow(dead_code)]
pub fn record_active_guild(guild_id: u64) {
    if is_snowflake(guild_id) {
        LAST_GUILD_ID.store(guild_id, Ordering::Relaxed);
        crate::api::state::hydrate_guild_async(guild_id);
    } else if guild_id == 0 || guild_id == u64::MAX {
        LAST_GUILD_ID.store(0, Ordering::Relaxed);
    }
}

pub(super) fn record_hovered_message(message_id: u64, channel_id: u64) {
    let target = if is_snowflake(message_id) && is_snowflake(channel_id) {
        (message_id, channel_id)
    } else {
        (0, 0)
    };
    *MESSAGE_TARGET.lock().unwrap_or_else(|error| error.into_inner()) = target;
}

pub(super) fn message_context() -> LiveUiContext {
    let (message_id, channel_id) = *MESSAGE_TARGET.lock().unwrap_or_else(|error| error.into_inner());
    LiveUiContext {
        message_id,
        channel_id,
        guild_id: crate::api::state::channel_guild_id(channel_id).unwrap_or_default(),
        user_id: 0,
    }
}

pub(crate) fn clear_message_context() {
    LAST_PROFILE_USER_ID.store(0, Ordering::Relaxed);
    clear_active_channel();
    super::message_decorations::clear_rendered_rows();
    super::message_accessories::clear_cache();
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LiveUiContext {
    pub user_id: u64,
    pub message_id: u64,
    pub channel_id: u64,
    pub guild_id: u64,
}

pub(super) fn selected_channel_id() -> u64 {
    LAST_CHANNEL_ID.load(Ordering::Relaxed)
}

pub fn live_context() -> LiveUiContext {
    let channel_id = selected_channel_id();
    let mut guild_id = LAST_GUILD_ID.load(Ordering::Relaxed);
    if guild_id == 0
        && is_snowflake(channel_id)
        && let Some(gid) = crate::api::state::channel_guild_id(channel_id)
        && is_snowflake(gid)
    {
        LAST_GUILD_ID.store(gid, Ordering::Relaxed);
        guild_id = gid;
    }
    LiveUiContext {
        user_id: LAST_PROFILE_USER_ID.load(Ordering::Relaxed),
        message_id: 0,
        channel_id,
        guild_id,
    }
}

#[cfg(windows)]
pub(crate) fn key_held(key: i32) -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetKeyState(key: i32) -> i16;
    }
    // SAFETY: GetKeyState only reads the calling thread's keyboard state.
    unsafe { GetKeyState(key) < 0 }
}

pub fn add_click_modifiers(payload: &mut Value) {
    let [ctrl, alt, shift, meta] = match crate::patches::middle_click_tweaks::MOUSE_RELEASE.get() {
        Some(release) => release.modifiers.map(|key| key != 0),
        #[cfg(windows)]
        None => [
            key_held(0x11),
            key_held(0x12),
            key_held(0x10),
            key_held(0x5B) || key_held(0x5C),
        ],
        #[cfg(not(windows))]
        None => [false; 4],
    };
    payload["shiftKey"] = json!(shift);
    payload["ctrlKey"] = json!(ctrl);
    payload["altKey"] = json!(alt);
    payload["metaKey"] = json!(meta);
}

pub const VALID_SLOTS: &[&str] = &[
    "context_menu",
    "message_decoration",
    "message_accessory",
    "message_popover",
    "chat_button",
    "chat_panel",
    "add_friend",
    "incoming_call",
    "inbox_tab",
    "user_area",
    "header_bar",
    "member_list",
    "server_list",
    "nickname_icon",
    "profile_section",
    "profile_theme",
    "profile_draft",
    "expression_picker",
    "gif_picker",
    "window_menu",
    "user_mention",
    MENTION_AVATAR,
    INPUT_AVATAR,
    ROLE_MENTION_ICONS,
    "spoiler_shortcut",
    LINK_TOOLTIP,
    INLINE_TEXT_STYLE,
    CODE_BLOCK_TOKENS,
    MARKDOWN_TABLE,
    MARKDOWN_BODY,
    MARKDOWN_SYNTAX,
];

#[derive(Clone, Debug)]
pub struct ExtensionEntry {
    pub slot: String,
    pub target: String, // e.g. context menu navId ("message", "user-context"), or "" for global slots
    pub id: String,
    pub owner: String,
    pub meta: Value,
    pub hidden: bool,
}

static REGISTRY: RwLock<Vec<ExtensionEntry>> = RwLock::new(Vec::new());
static ACTIVE_SLOTS: AtomicU64 = AtomicU64::new(0);
const CHAT_SPOILERS: u64 = 1 << 23;
const GUILD_MENTION: u64 = 1 << 25;

static EXPRESSIONS: AtomicU64 = AtomicU64::new(0);
static GIFS: AtomicU64 = AtomicU64::new(0);

// Only the Attach popup reserves native pane-specific callbacks.
const ATTACH_MENU: u64 = 1 << 24;

fn changed_slot(slot: &str, target: &str) -> u64 {
    if slot == "context_menu" && target == "channel-attach" {
        ATTACH_MENU
    } else {
        slot_bit(slot)
    }
}

pub(crate) fn picker_revision(slot: &str) -> u64 {
    match slot {
        "expression_picker" => EXPRESSIONS.load(Ordering::Acquire),
        "gif_picker" => GIFS.load(Ordering::Acquire),
        _ => 0,
    }
}

// Invalidate old native tiles before publishing new metadata. Redraw only
// after releasing REGISTRY, including removal of the last visible provider.
fn publish_changes(registry: std::sync::RwLockWriteGuard<'_, Vec<ExtensionEntry>>, mask: u64) {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if mask & ATTACH_MENU != 0 {
        super::context_menu::attachment_menu_changed();
    }
    let expressions = mask & slot_bit("expression_picker") != 0;
    let gifs = mask & slot_bit("gif_picker") != 0;
    if expressions {
        EXPRESSIONS.fetch_add(1, Ordering::Release);
    }
    if gifs {
        GIFS.fetch_add(1, Ordering::Release);
    }
    let syntax = (mask & slot_bit(MARKDOWN_SYNTAX) != 0).then(|| markdown_syntax_rules(&registry));
    drop(registry);
    if let Some(rules) = syntax {
        super::message_decorations::markdown_syntax::set_rules(rules);
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if mask & slot_bit(INPUT_AVATAR) != 0 {
        super::composer::refresh_input_mentions();
    }
    if expressions {
        // The expression picker also hosts the GIF collections page.
        crate::components::expression_picker::redraw();
    } else if gifs {
        #[cfg(all(windows, target_arch = "x86_64"))]
        crate::components::gif_picker::redraw();
    }
}

// Visible plugin delimiters in registration order, so the first plugin to
// claim a delimiter keeps it.
fn markdown_syntax_rules(registry: &[ExtensionEntry]) -> Vec<super::message_decorations::markdown_syntax::Rule> {
    registry
        .iter()
        .filter(|e| !e.hidden && e.slot == MARKDOWN_SYNTAX)
        .filter_map(|e| super::message_decorations::markdown_syntax::parse_rule(&e.meta))
        .collect()
}

fn recorder(slot: &str, meta: &Value) -> bool {
    slot == "chat_button" && meta["nativeAction"] == "record-voice-message"
}

// A retained microphone glyph can outlive the button that drew it. Allocate
// its identity in Rust, including on replacement with identical metadata.
fn renew_recorder(slot: &str, meta: &mut Value) -> bool {
    if !recorder(slot, meta) {
        return false;
    }
    meta["instance"] = Value::String(super::commands::generate_id());
    true
}

// A badge keeps its handler through count and style updates. Only a new
// registration can claim the same target under a different handler.
pub(super) const BADGE_INSTANCE: &str = "__railBadge";

// A search can publish many patches. Keep its registration identity through
// those patches, but never deliver an old action to a replacement handler.
pub(crate) const PICKER_INSTANCE: &str = "__pickerSource";

fn picker(slot: &str) -> bool {
    matches!(slot, "expression_picker" | "gif_picker")
}

fn ensure_badge_instance(slot: &str, meta: &mut Value) {
    if slot == "server_list"
        && meta["clickable"] == true
        && matches!(meta["position"].as_str(), Some("guild" | "folder"))
        && meta.get(BADGE_INSTANCE).is_none()
    {
        meta[BADGE_INSTANCE] = Value::String(super::commands::generate_id());
    }
}

#[inline]
fn slot_bit(slot: &str) -> u64 {
    match slot {
        "context_menu" => 1 << 0,
        "message_decoration" => 1 << 1,
        "message_accessory" => 1 << 2,
        "message_popover" => 1 << 3,
        "chat_button" => 1 << 4,
        "user_area" => 1 << 5,
        "header_bar" => 1 << 6,
        "member_list" => 1 << 7,
        "server_list" => 1 << 8,
        "nickname_icon" => 1 << 9,
        "profile_section" => 1 << 10,
        "expression_picker" => 1 << 11,
        "gif_picker" => 1 << 12,
        "window_menu" => 1 << 13,
        "user_mention" => 1 << 14,
        "spoiler_shortcut" => 1 << 15,
        LINK_TOOLTIP => 1 << 16,
        MENTION_AVATAR => 1 << 17,
        INLINE_TEXT_STYLE => 1 << 18,
        CODE_BLOCK_TOKENS => 1 << 19,
        MARKDOWN_TABLE => 1 << 20,
        MARKDOWN_BODY => 1 << 28,
        MARKDOWN_SYNTAX => 1 << 29,
        "profile_theme" => 1 << 21,
        "profile_draft" => 1 << 22,
        ROLE_MENTION_ICONS => 1 << 26,
        INPUT_AVATAR => 1 << 27,
        "chat_panel" => 1 << 30,
        "add_friend" => 1 << 31,
        "incoming_call" => 1 << 32,
        "inbox_tab" => 1 << 33,
        _ => 0,
    }
}

fn recompute_active_slots(reg: &[ExtensionEntry]) {
    let mut mask = 0u64;
    let mut message_rules = false;
    for e in reg {
        message_rules |= message_rule(&e.slot);
        if !e.hidden {
            mask |= slot_bit(&e.slot);
            if e.slot == "spoiler_shortcut" && e.meta["scope"] == "chat" {
                mask |= CHAT_SPOILERS;
            }
            if e.slot == "user_mention" && e.meta.get("guildId").is_some() {
                mask |= GUILD_MENTION;
            }
        }
    }
    MESSAGE_RULES_REGISTERED.store(message_rules, Ordering::Release);
    ACTIVE_SLOTS.store(mask, Ordering::Release);
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn needs_mention_row() -> bool {
    ACTIVE_SLOTS.load(Ordering::Acquire) & (GUILD_MENTION | slot_bit(MENTION_AVATAR) | slot_bit(ROLE_MENTION_ICONS))
        != 0
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpoilerScope {
    Message,
    Chat,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn observes_chat_spoilers() -> bool {
    ACTIVE_SLOTS.load(Ordering::Acquire) & CHAT_SPOILERS != 0
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn spoiler_shortcut(ctrl: bool, shift: bool, alt: bool) -> Option<SpoilerScope> {
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let entry = reg.iter().find(|e| {
        !e.hidden
            && e.slot == "spoiler_shortcut"
            && e.meta["ctrlKey"] == ctrl
            && e.meta["shiftKey"] == shift
            && e.meta["altKey"] == alt
    })?;
    Some(if entry.meta["scope"] == "chat" {
        SpoilerScope::Chat
    } else {
        SpoilerScope::Message
    })
}

fn shortcuts_changed() {
    super::message_decorations::clear_spoiler_shortcuts();
    super::message_decorations::request_redraw();
}

const LINK_TOOLTIP: &str = "message_link_tooltip";
pub(super) const INLINE_TEXT_STYLE: &str = "inline_text_style";
pub(super) const CODE_BLOCK_TOKENS: &str = "code_block_tokens";
pub(super) const MARKDOWN_TABLE: &str = "markdown_table";
pub(super) const MARKDOWN_BODY: &str = "markdown_body";
pub(super) const MARKDOWN_SYNTAX: &str = "markdown_syntax";
static MESSAGE_RULES_REGISTERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn message_rule(slot: &str) -> bool {
    matches!(
        slot,
        LINK_TOOLTIP | INLINE_TEXT_STYLE | CODE_BLOCK_TOKENS | MARKDOWN_TABLE | MARKDOWN_BODY
    )
}

fn inline_decoration(slot: &str) -> bool {
    matches!(slot, "user_mention" | MENTION_AVATAR | ROLE_MENTION_ICONS) || message_rule(slot)
}

fn message_slot(slot: &str) -> bool {
    slot == "message_accessory" || inline_decoration(slot)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn markdown_table(channel: u64, message: u64) -> Option<super::message_decorations::markdown_tables::Rule> {
    if !has_visible_slot(MARKDOWN_TABLE) {
        return None;
    }
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let entry = reg.iter().find(|e| {
        !e.hidden
            && e.slot == MARKDOWN_TABLE
            && e.target.parse() == Ok(message)
            && e.meta["channelId"].as_str().and_then(|s| s.parse::<u64>().ok()) == Some(channel)
    })?;
    Some(super::message_decorations::markdown_tables::Rule {
        source: entry.meta["source"].as_str()?.to_owned(),
        selected: u16::try_from(entry.meta["selected"].as_u64()?).ok()?,
    })
}

/// The Markdown source that replaces one rendered message body, if a plugin registered it.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn markdown_body(channel: u64, message: u64) -> Option<String> {
    if !has_visible_slot(MARKDOWN_BODY) {
        return None;
    }
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let entry = reg.iter().find(|e| {
        !e.hidden
            && e.slot == MARKDOWN_BODY
            && e.target.parse() == Ok(message)
            && e.meta["channelId"].as_str().and_then(|s| s.parse::<u64>().ok()) == Some(channel)
    })?;
    entry.meta["source"].as_str().map(str::to_owned)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn code_block_tokens(
    channel: u64,
    message: u64,
    code: &str,
    language: &str,
) -> Option<Vec<super::message_decorations::code_tokens::CodeToken>> {
    use super::message_decorations::code_tokens::CodeToken;
    if !has_visible_slot(CODE_BLOCK_TOKENS) {
        return None;
    }
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let entry = reg.iter().find(|e| {
        !e.hidden
            && e.slot == CODE_BLOCK_TOKENS
            && e.target.parse() == Ok(message)
            && e.meta["channelId"].as_str().and_then(|s| s.parse::<u64>().ok()) == Some(channel)
            && e.meta["code"].as_str() == Some(code)
            && e.meta["language"].as_str().is_none_or(|name| name == language)
    })?;
    entry.meta["tokens"].as_array()?.iter().map(CodeToken::read).collect()
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) struct InlineTextStyle {
    pub text: String,
    pub color: Option<String>,
    pub background: Option<String>,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn inline_text_styles(channel: u64, message: u64) -> Vec<InlineTextStyle> {
    if !has_visible_slot(INLINE_TEXT_STYLE) {
        return Vec::new();
    }
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    reg.iter()
        .filter(|e| {
            !e.hidden
                && e.slot == INLINE_TEXT_STYLE
                && e.target.parse() == Ok(message)
                && e.meta["channelId"].as_str().and_then(|s| s.parse::<u64>().ok()) == Some(channel)
        })
        .filter_map(|e| {
            Some(InlineTextStyle {
                text: e.meta["text"].as_str()?.to_owned(),
                color: e.meta["color"].as_str().map(str::to_owned),
                background: e.meta["background"].as_str().map(str::to_owned),
            })
        })
        .collect()
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn message_link_tooltip(
    channel: u64,
    message: u64,
    target_channel: u64,
    target_message: u64,
) -> Option<String> {
    registered_tooltip(channel, message, target_channel, target_message, false)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn registered_tooltip(
    channel: u64,
    message: u64,
    target_channel: u64,
    target_message: u64,
    reply: bool,
) -> Option<String> {
    if !has_visible_slot(LINK_TOOLTIP) {
        return None;
    }
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let entry = reg.iter().find(|entry| {
        let matches = |key: &str, id| entry.meta[key].as_str().and_then(|s| s.parse::<u64>().ok()) == Some(id);
        entry.slot == LINK_TOOLTIP
            && !entry.hidden
            && (entry.meta["reply"] == true) == reply
            && entry.target.parse() == Ok(message)
            && matches("channelId", channel)
            && matches("targetChannelId", target_channel)
            && matches("targetMessageId", target_message)
    })?;
    Some(entry.meta["tooltip"].as_str()?.to_owned())
}

// Inline and block styles expire with their source. A link preview belongs to both
// messages. Retire hidden providers too, as they may be re-enabled later.
pub(crate) fn forget_message_rules(message: Option<u64>) {
    remove_message_rules(|e| {
        message.is_none_or(|id| {
            e.target.parse() == Ok(id)
                || (e.slot == LINK_TOOLTIP
                    && e.meta["targetMessageId"].as_str().and_then(|s| s.parse().ok()) == Some(id))
        })
    });
}

// A preview can reference another channel. Its prior permission check is
// invalid even when the message containing the link is still visible.
pub(crate) fn forget_message_access(affected: impl Fn(&str) -> bool) {
    remove_message_rules(|e| {
        e.meta["channelId"].as_str().is_none_or(&affected)
            || e.slot == LINK_TOOLTIP && e.meta["targetChannelId"].as_str().is_none_or(&affected)
    });
}

pub(crate) fn has_message_rules() -> bool {
    MESSAGE_RULES_REGISTERED.load(Ordering::Acquire)
}

fn remove_message_rules(remove: impl Fn(&ExtensionEntry) -> bool) {
    if !has_message_rules() {
        return;
    }
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let before = reg.len();
    reg.retain(|e| !message_rule(&e.slot) || !remove(e));
    if before != reg.len() {
        recompute_active_slots(&reg);
        drop(reg);
        super::message_decorations::request_redraw();
    }
}

const MENTION_AVATAR: &str = "user_mention_avatar";
pub(crate) const INPUT_AVATAR: &str = "input_mention_avatar";
pub(crate) const ROLE_MENTION_ICONS: &str = "role_mention_icons";

fn valid_id(id: &str) -> bool {
    !id.starts_with(['+', '0']) && id.parse().is_ok_and(is_snowflake)
}

// Construct the native media URL here. Never pass arbitrary plugin URLs
// or a different user's avatar to the rich text loader.
fn avatar_rule(user: &str, meta: &Value) -> Result<Value, String> {
    if !valid_id(user) {
        return Err("expected a user ID".into());
    }
    let guild = match meta.get("guildId") {
        None => None,
        Some(Value::String(id)) if valid_id(id) => Some(id),
        _ => return Err("expected a guild ID".into()),
    };
    let path = match meta.get("avatar") {
        Some(Value::String(hash)) => {
            let digits = hash.strip_prefix("a_").unwrap_or(hash);
            if digits.len() != 32 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("expected a Discord avatar hash".into());
            }
            match guild {
                Some(guild) => format!("guilds/{guild}/users/{user}/avatars/{hash}"),
                None => format!("avatars/{user}/{hash}"),
            }
        }
        Some(Value::Null) if guild.is_none() => {
            let index = meta["defaultIndex"]
                .as_u64()
                .filter(|&n| n < 6)
                .ok_or("expected a default avatar index")?;
            format!("embed/avatars/{index}")
        }
        _ => return Err("expected a Discord avatar".into()),
    };
    Ok(json!({"guildId":guild,"url":format!("https://cdn.discordapp.com/{path}.png?size=32")}))
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn user_mention_avatar(user: u64, guild: Option<u64>) -> Option<String> {
    mention_value(MENTION_AVATAR, "url", user, guild)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn input_mention_avatar(user: u64, guild: Option<u64>) -> Option<String> {
    mention_value(INPUT_AVATAR, "url", user, guild)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(crate) fn user_mention_color(user: u64, guild: Option<u64>) -> Option<String> {
    mention_value("user_mention", "color", user, guild)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn mention_value(slot: &str, field: &str, user: u64, guild: Option<u64>) -> Option<String> {
    if !has_visible_slot(slot) {
        return None;
    }
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let mut global = None;
    for e in reg
        .iter()
        .filter(|e| !e.hidden && e.slot == slot && e.target.parse() == Ok(user))
    {
        match e.meta["guildId"].as_str() {
            Some(id) if guild.is_some() && id.parse::<u64>().ok() == guild => {
                return e.meta[field].as_str().map(str::to_owned);
            }
            None if global.is_none() => global = e.meta[field].as_str(),
            _ => {}
        }
    }
    global.map(str::to_owned)
}

pub(crate) fn clear_account_mentions() {
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let mut removed = 0;
    reg.retain(|e| {
        let clear = matches!(e.slot.as_str(), MENTION_AVATAR | INPUT_AVATAR)
            || e.slot == "user_mention" && e.meta.get("guildId").is_some();
        if clear {
            removed |= slot_bit(&e.slot);
        }
        !clear
    });
    if removed != 0 {
        recompute_active_slots(&reg);
        publish_changes(reg, removed);
    }
    if removed & !slot_bit(INPUT_AVATAR) != 0 {
        super::message_decorations::request_redraw();
    }
}

pub(crate) fn valid_text_color(value: &Value) -> bool {
    value.as_str().is_some_and(|color| {
        crate::components::plugin_modal::hex_to_hsla(color).is_some()
            || color.strip_prefix("theme:").is_some_and(|token| {
                !token.is_empty()
                    && token
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            })
    })
}

fn profile_action(slot: &str) -> bool {
    matches!(slot, "profile_theme" | "profile_draft")
}

pub fn register(owner: &str, slot: &str, target: &str, id: &str, meta: Value) -> Result<(), String> {
    if !VALID_SLOTS.contains(&slot) {
        return Err(format!("unknown UI extension slot: {slot}"));
    }
    if profile_action(slot) {
        let stage = slot == "profile_draft" && meta.get("field").is_some();
        if stage && !matches!(meta["field"].as_str(), Some("displayName" | "pronouns" | "bio")) {
            return Err("expected a displayName, pronouns or bio field".into());
        }
        #[cfg(not(test))]
        {
            #[cfg(all(windows, target_arch = "x86_64"))]
            let available = if slot == "profile_draft" {
                super::profile_sections::draft::available()
                    && (!stage || super::profile_sections::draft::stage_available())
            } else {
                super::profile_sections::theme::available()
            };
            #[cfg(not(all(windows, target_arch = "x86_64")))]
            let available = false;
            if !available {
                return Err(format!("native {slot} controls are unavailable"));
            }
        }
        if !target.is_empty()
            || !meta["instance"].as_str().is_some_and(valid_id)
            || !meta["label"]
                .as_str()
                .is_some_and(|label| !label.trim().is_empty() && !label.chars().any(char::is_control))
        {
            return Err("a profile editor action needs a label and registration ID".into());
        }
    }
    if slot == "server_list" {
        if meta.get(BADGE_INSTANCE).is_some() {
            return Err("reserved server list field".into());
        }
        super::server_list::validate_position(target, &meta, &Value::Null)?;
    }
    if slot == INLINE_TEXT_STYLE {
        #[cfg(not(test))]
        if !super::message_decorations::inline_text_styles_available() {
            return Err("native inline text styles are unavailable".into());
        }
        if !valid_id(target)
            || !meta["channelId"].as_str().is_some_and(valid_id)
            || !meta["text"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
            || (meta["color"].is_null() && meta["background"].is_null())
            || ["color", "background"]
                .iter()
                .any(|&k| !meta[k].is_null() && !valid_text_color(&meta[k]))
        {
            return Err(
                "an inline style needs channel and message IDs, up to 128 bytes of text and a color or background"
                    .into(),
            );
        }
    }
    if slot == LINK_TOOLTIP {
        #[cfg(not(test))]
        if !super::message_decorations::message_link_tooltips_available() {
            return Err("native message link tooltips are unavailable".into());
        }
        if !valid_id(target)
            || !(meta["reply"].is_null() || meta["reply"].is_boolean())
            || !["channelId", "targetChannelId", "targetMessageId"]
                .iter()
                .all(|&key| meta[key].as_str().is_some_and(valid_id))
            || !meta["tooltip"]
                .as_str()
                .is_some_and(|t| !t.trim().is_empty() && t.len() <= 4096 && !t.contains('\0'))
        {
            return Err("message link tooltips require source and target IDs and up to 4096 bytes of text".into());
        }
    }
    if slot == "spoiler_shortcut" {
        #[cfg(not(test))]
        if !super::message_decorations::spoiler_shortcuts_available() {
            return Err("native spoiler shortcuts are unavailable".into());
        }
        if meta
            .get("scope")
            .is_some_and(|s| !matches!(s.as_str(), Some("chat" | "message")))
        {
            return Err("a spoiler shortcut must target a message or chat".into());
        }
        #[cfg(not(test))]
        if meta["scope"] == "chat" && !super::message_decorations::chat_spoilers_available() {
            return Err("native chat spoiler shortcuts are unavailable".into());
        }
        let keys = ["ctrlKey", "shiftKey", "altKey"];
        if !target.is_empty() || !keys.iter().all(|&k| meta[k].is_boolean()) || !keys.iter().any(|&k| meta[k] == true) {
            return Err("a spoiler shortcut needs a modifier".into());
        }
    }
    if slot == MARKDOWN_SYNTAX {
        use super::message_decorations::markdown_syntax;
        #[cfg(not(test))]
        if !markdown_syntax::available(meta.get("emoji").is_some()) {
            return Err("native Markdown syntax rules are unavailable".into());
        }
        if !target.is_empty() || markdown_syntax::parse_rule(&meta).is_none() {
            return Err(
                "a Markdown syntax rule needs non-native punctuation delimiters and a native style or valid custom emoji"
                    .into(),
            );
        }
    }
    if slot == "user_mention" {
        let guild = meta.get("guildId");
        #[cfg(not(test))]
        if !super::message_decorations::user_mentions_available(guild.is_some()) {
            return Err("native user mentions are unavailable".into());
        }
        if guild.is_some_and(|id| !id.as_str().is_some_and(valid_id)) {
            return Err("expected a guild ID".into());
        }
        if !valid_id(target) || !valid_text_color(&meta["color"]) {
            return Err("a user mention needs a user ID and color".into());
        }
    }
    let mut meta = if slot == MARKDOWN_TABLE {
        use super::message_decorations::markdown_tables;
        #[cfg(not(test))]
        if !markdown_tables::available() {
            return Err("native Markdown tables are unavailable".into());
        }
        if !valid_id(target) || !meta["channelId"].as_str().is_some_and(valid_id) {
            return Err("a Markdown table needs channel and message IDs".into());
        }
        let source = meta["source"].as_str().ok_or("a Markdown table needs a source")?;
        let selected = markdown_tables::selection(source, meta.get("startLines"))
            .ok_or("expected complete plain tables and distinct table start lines")?;
        json!({"source":source, "channelId": meta["channelId"], "selected":selected})
    } else if slot == MARKDOWN_BODY {
        use super::message_decorations::markdown_tables;
        #[cfg(not(test))]
        if !markdown_tables::body_available() {
            return Err("native Markdown bodies are unavailable".into());
        }
        if !valid_id(target) || !meta["channelId"].as_str().is_some_and(valid_id) {
            return Err("a Markdown body needs channel and message IDs".into());
        }
        let source = meta["source"].as_str().ok_or("a Markdown body needs a source")?;
        if !markdown_tables::body_source(source) {
            return Err("expected 1 to 16384 bytes of text without control characters".into());
        }
        json!({"source":source, "channelId": meta["channelId"]})
    } else if slot == CODE_BLOCK_TOKENS {
        use super::message_decorations::code_tokens;
        #[cfg(not(test))]
        if !code_tokens::available() {
            return Err("native code block tokens are unavailable".into());
        }
        if !valid_id(target) || !meta["channelId"].as_str().is_some_and(valid_id) {
            return Err("code block tokens require a channel and message ID".into());
        }
        code_tokens::prepare(&meta)
            .ok_or("expected up to 16384 bytes of code and 1–1024 sorted, disjoint RGB tokens on grapheme boundaries")?
    } else if matches!(slot, MENTION_AVATAR | INPUT_AVATAR) {
        #[cfg(not(test))]
        if slot == INPUT_AVATAR && !super::message_decorations::input_avatars_available() {
            return Err("native input mention avatars are unavailable".into());
        }
        #[cfg(not(test))]
        if slot == MENTION_AVATAR && !super::message_decorations::mention_avatars_available() {
            return Err("native mention avatars are unavailable".into());
        }
        avatar_rule(target, &meta)?
    } else if slot == ROLE_MENTION_ICONS {
        #[cfg(not(test))]
        if !super::message_decorations::role_mention_icons_available() {
            return Err("native role mention icons are unavailable".into());
        }
        if !target.is_empty() || meta.as_object().is_none_or(|fields| !fields.is_empty()) {
            return Err("role mention icons use the rendering guild's stored icons".into());
        }
        meta
    } else {
        meta
    };
    let accessory_factory =
        slot == "message_accessory" && meta[super::message_accessories::FACTORY].as_bool() == Some(true);
    let global_factory = accessory_factory && target.is_empty();
    let id = if global_factory { id } else { id.trim() };
    if id.is_empty() && !global_factory {
        return Err("extension id is required".to_owned());
    }
    let hidden = is_hidden(slot, owner, id);
    if picker(slot) {
        static SOURCES: AtomicU64 = AtomicU64::new(1);
        let fields = meta.as_object_mut().ok_or("a picker needs object metadata")?;
        fields.insert(PICKER_INSTANCE.into(), SOURCES.fetch_add(1, Ordering::Relaxed).into());
    }
    ensure_badge_instance(slot, &mut meta);
    let sidebar_header = slot == "header_bar" && meta["location"] == "sidebartoolbar";
    let mut redraw = renew_recorder(slot, &mut meta)
        || matches!(slot, "header_bar" | "chat_panel" | "add_friend" | "inbox_tab")
        || profile_action(slot)
        || slot == "chat_button" && meta["chat"] == "edit";
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    if (message_rule(slot)
        || matches!(
            slot,
            MENTION_AVATAR | INPUT_AVATAR | ROLE_MENTION_ICONS | MARKDOWN_SYNTAX
        ))
        && reg
            .iter()
            .filter(|e| e.slot == slot && e.owner == owner && (e.target != target || e.id != id))
            .count()
            >= if slot == MARKDOWN_SYNTAX {
                super::message_decorations::markdown_syntax::PER_PLUGIN
            } else if matches!(slot, CODE_BLOCK_TOKENS | MARKDOWN_TABLE | MARKDOWN_BODY) {
                64
            } else {
                256
            }
    {
        return Err(format!("too many {slot} rules"));
    }
    let scoped = reg
        .iter()
        .position(|entry| entry.owner == owner && entry.slot == slot && entry.target == target && entry.id == id);
    if slot == "message_accessory" {
        // Factory identifiers share one namespace. Replace the entry in place,
        // since changing its order also changes successive splice positions.
        let factory = if global_factory {
            reg.iter().position(|entry| is_global_accessory_factory(entry, id))
        } else {
            None
        };
        if let Some(index) = factory.or(scoped) {
            let entry = &mut reg[index];
            let factory_changed = accessory_factory || super::message_accessories::is_factory(entry);
            let previous_owner = std::mem::replace(&mut entry.owner, owner.to_owned());
            entry.meta = meta;
            entry.hidden = hidden;
            if let Some(scoped) = scoped.filter(|&scoped| scoped != index) {
                reg.remove(scoped);
            }
            recompute_active_slots(&reg);
            drop(reg);
            redraw_accessories(factory_changed);
            if factory == Some(index) && previous_owner != owner {
                retire_accessory_factory(previous_owner, id.to_owned());
            }
            return Ok(());
        }
    }
    let entry = ExtensionEntry {
        slot: slot.to_owned(),
        target: target.to_owned(),
        id: id.to_owned(),
        owner: owner.to_owned(),
        meta,
        hidden,
    };
    let row_factory = slot != "message_accessory" && super::message_accessories::is_factory(&entry);
    if matches!(slot, "server_list" | MARKDOWN_TABLE | MARKDOWN_BODY)
        && let Some(index) = scoped
    {
        // Replacing a table selection or a rail item preserves its priority.
        reg[index] = entry;
    } else {
        if let Some(index) = scoped {
            redraw |= recorder(slot, &reg.remove(index).meta);
        }
        reg.push(entry);
    }
    recompute_active_slots(&reg);
    publish_changes(reg, changed_slot(slot, target));
    redraw_sidebar_header(sidebar_header);
    if slot == "chat_button" {
        crate::plugin_api::chat_buttons::sync_menu();
    }
    if slot == "spoiler_shortcut" {
        shortcuts_changed();
    }
    if message_slot(slot) || row_factory {
        redraw_accessories(accessory_factory || row_factory);
    }
    if slot == "server_list" {
        super::server_list::redraw();
    } else if redraw {
        if slot == "header_bar" {
            super::header_bar::redraw_toolbar();
        }
        crate::components::gpui::redraw_workspace();
    }
    Ok(())
}

fn is_global_accessory_factory(entry: &ExtensionEntry, id: &str) -> bool {
    entry.slot == "message_accessory"
        && entry.target.is_empty()
        && entry.id == id
        && super::message_accessories::is_factory(entry)
}

pub(crate) fn unregister_accessory_factory(id: &str) -> bool {
    let mut reg = REGISTRY.write().unwrap_or_else(|error| error.into_inner());
    let Some(index) = reg.iter().position(|entry| is_global_accessory_factory(entry, id)) else {
        return false;
    };
    let entry = reg.remove(index);
    #[cfg(all(windows, target_arch = "x86_64"))]
    super::message_decorations::press::removed(&entry);
    recompute_active_slots(&reg);
    drop(reg);
    redraw_accessories(true);
    retire_accessory_factory(entry.owner, entry.id);
    true
}

fn retire_accessory_factory(owner: String, id: String) {
    crate::bridge::dispatch_event(
        "equicord:message-accessory-retired",
        json!({ "owner": owner, "id": id }),
    );
}

pub(crate) fn take_show_action(entry: &ExtensionEntry) -> Option<Value> {
    let action = entry.meta.get("showAction")?.as_str()?;
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let live = reg.iter_mut().find(|e| {
        !e.hidden && e.owner == entry.owner && e.slot == entry.slot && e.target == entry.target && e.id == entry.id
    })?;
    if live.meta["showAction"] != action {
        return None;
    }
    live.meta.as_object_mut()?.remove("showAction");
    Some(json!({
        "slot": entry.slot,
        "owner": entry.owner,
        "target": entry.target,
        "id": entry.id,
        "action": action
    }))
}

pub fn unregister(owner: &str, slot: &str, target: &str, id: &str) -> bool {
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let before = reg.len();
    let mut factory_removed = false;
    let mut redraw = profile_action(slot) || matches!(slot, "chat_panel" | "add_friend" | "inbox_tab");
    let mut sidebar_header = false;
    reg.retain(|entry| {
        let remove = entry.owner == owner && entry.slot == slot && entry.target == target && entry.id == id;
        #[cfg(all(windows, target_arch = "x86_64"))]
        if remove {
            super::message_decorations::press::removed(entry);
        }
        redraw |= remove && recorder(slot, &entry.meta);
        sidebar_header |= remove && slot == "header_bar" && entry.meta["location"] == "sidebartoolbar";
        factory_removed |= remove && super::message_accessories::is_factory(entry);
        !remove
    });
    let changed = reg.len() != before;
    if changed {
        recompute_active_slots(&reg);
    }
    publish_changes(reg, if changed { changed_slot(slot, target) } else { 0 });
    redraw_sidebar_header(sidebar_header);
    if changed && slot == "spoiler_shortcut" {
        shortcuts_changed();
    }
    if changed && slot == "chat_button" {
        crate::plugin_api::chat_buttons::sync_menu();
    }
    if changed && slot == "inbox_tab" {
        super::inbox::removed(owner, Some(id));
        crate::components::gpui::redraw_workspace();
    }
    if changed && slot == "server_list" {
        super::server_list::redraw();
    }
    if changed && redraw {
        crate::components::gpui::redraw_workspace();
    }
    if changed && (message_slot(slot) || factory_removed) {
        redraw_accessories(factory_removed);
    }
    changed
}

/// Merge `patch` fields into an existing registered UI extension's `meta` object.
/// Enables dynamic inline text, labels, badge counters, and `UiNode` updates without
/// unregistering or losing click handlers.
pub fn update(owner: &str, slot: &str, target: &str, id: &str, patch: Value) -> bool {
    update_if(owner, slot, target, id, patch, |_| true)
}

// A click or outside dismissal can race a plugin reopening the menu under
// the same button ID. Check the exact menu again under the update lock.
pub(super) fn update_menu(entry: &ExtensionEntry, menu: Value) -> bool {
    update_if(
        &entry.owner,
        &entry.slot,
        &entry.target,
        &entry.id,
        json!({ "menu": menu }),
        |live| {
            !live.hidden
                && live.meta["menuSession"] == entry.meta["menuSession"]
                && live.meta["menu"] == entry.meta["menu"]
        },
    )
}

fn update_if(
    owner: &str,
    slot: &str,
    target: &str,
    id: &str,
    patch: Value,
    accepts: impl FnOnce(&ExtensionEntry) -> bool,
) -> bool {
    if matches!(
        slot,
        "spoiler_shortcut" | MENTION_AVATAR | INPUT_AVATAR | ROLE_MENTION_ICONS
    ) || profile_action(slot)
        || message_rule(slot)
        || slot == "user_mention" && (patch.get("guildId").is_some() || !valid_text_color(&patch["color"]))
    {
        return false;
    }
    let mut redraw = patch.get("menu").is_some()
        || slot == "chat_button" && (patch.get("chatBarButtonWrapper").is_some() || patch.get("messageIds").is_some());
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let Some(entry) = reg
        .iter_mut()
        .find(|e| e.owner == owner && e.slot == slot && e.target == target && e.id == id)
    else {
        return false;
    };
    if !accepts(entry)
        || picker(slot) && (!patch.is_object() || patch.get(PICKER_INSTANCE).is_some())
        || slot == "server_list"
            && (patch.get(BADGE_INSTANCE).is_some()
                || super::server_list::validate_position(target, &entry.meta, &patch).is_err())
    {
        return false;
    }
    let replace = slot == "chat_button"
        && ["nativeAction", "instance", "chat", "disabled"]
            .iter()
            .any(|&key| patch.get(key).is_some_and(|value| Some(value) != entry.meta.get(key)));
    redraw |= (replace || !patch.is_object()) && recorder(slot, &entry.meta);
    let sidebar_header =
        slot == "header_bar" && (entry.meta["location"] == "sidebartoolbar" || patch["location"] == "sidebartoolbar");
    if let (Some(dst), Some(src)) = (entry.meta.as_object_mut(), patch.as_object()) {
        if slot == "server_list" && src.iter().all(|(key, value)| dst.get(key) == Some(value)) {
            return true;
        }
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    } else {
        entry.meta = patch;
    }
    ensure_badge_instance(slot, &mut entry.meta);
    redraw |= replace && renew_recorder(slot, &mut entry.meta);
    publish_changes(reg, changed_slot(slot, target));
    redraw_sidebar_header(sidebar_header);
    if message_slot(slot) {
        redraw_accessories(false);
    }
    if slot == "window_menu" {
        super::notifications::card::redraw();
    } else if slot == "server_list" {
        super::server_list::redraw();
    } else if redraw {
        crate::components::gpui::redraw_workspace();
    }
    true
}

pub fn clear_owner(owner: &str) {
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let before = reg.len();
    let mut shortcuts_removed = false;
    let mut accessories_removed = false;
    let mut factory_removed = false;
    let mut redraw = false;
    let mut sidebar_header = false;
    let mut rail_changed = false;
    let mut inbox_removed = false;
    let mut removed = 0;
    reg.retain(|entry| {
        if entry.owner != owner {
            return true;
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        super::message_decorations::press::removed(entry);
        shortcuts_removed |= entry.slot == "spoiler_shortcut";
        accessories_removed |= message_slot(&entry.slot);
        factory_removed |= super::message_accessories::is_factory(entry);
        redraw |= !entry.hidden && (profile_action(&entry.slot) || recorder(&entry.slot, &entry.meta));
        sidebar_header |= entry.slot == "header_bar" && entry.meta["location"] == "sidebartoolbar";
        inbox_removed |= entry.slot == "inbox_tab";
        rail_changed |= entry.slot == "server_list" && !entry.hidden;
        if !entry.hidden {
            removed |= changed_slot(&entry.slot, &entry.target);
        }
        false
    });
    if reg.len() != before {
        recompute_active_slots(&reg);
        publish_changes(reg, removed);
        redraw_sidebar_header(sidebar_header);
        crate::plugin_api::chat_buttons::sync_menu();
        if inbox_removed {
            super::inbox::removed(owner, None);
            redraw = true;
        }
        if rail_changed {
            super::server_list::redraw();
        }
        if redraw {
            crate::components::gpui::redraw_workspace();
        }
        if shortcuts_removed {
            shortcuts_changed();
        }
        if accessories_removed || factory_removed {
            redraw_accessories(factory_removed);
        }
    }
}

fn redraw_sidebar_header(changed: bool) {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if changed {
        crate::patches::sidebar_chat::redraw_header();
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let _ = changed;
}

fn redraw_accessories(factory_changed: bool) {
    if factory_changed {
        super::message_accessories::registry_changed();
    } else {
        super::message_decorations::request_redraw();
    }
}

pub fn hidden_key(slot: &str, owner: &str, id: &str) -> String {
    format!("uiElements.hidden.{slot}.{owner}.{id}")
}

// Equicord's switch for a plugin's buttons, `uiElements.<kind>.<name>.enabled`.
fn equicord_switch(slot: &str, name: &str) -> Option<String> {
    let kind = match slot {
        "chat_button" => "chatBarButtons",
        "message_popover" => "messagePopoverButtons",
        _ => return None,
    };
    Some(format!("uiElements.{kind}.{name}.enabled"))
}

fn switched_off(slot: &str, name: &str) -> bool {
    equicord_switch(slot, name).is_some_and(|key| crate::api::settings_model::value(&key) == Some(Value::Bool(false)))
}

pub fn is_hidden(slot: &str, owner: &str, id: &str) -> bool {
    crate::api::settings_model::get_or(&hidden_key(slot, owner, id), false)
        || switched_off(slot, owner)
        || switched_off(slot, id)
}

pub fn on_setting_changed(key: &str) {
    if !key.starts_with("uiElements.") {
        return;
    }
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let mut rail_changed = false;
    let mut shortcut_changed = false;
    let mut mentions_changed = false;
    let mut redraw = false;
    let mut changed = 0;
    for e in reg.iter_mut() {
        let hidden = is_hidden(&e.slot, &e.owner, &e.id);
        if hidden != e.hidden {
            redraw |= renew_recorder(&e.slot, &mut e.meta) || profile_action(&e.slot);
            changed |= changed_slot(&e.slot, &e.target);
        }
        rail_changed |= e.slot == "server_list" && e.hidden != hidden;
        shortcut_changed |= e.slot == "spoiler_shortcut" && e.hidden != hidden;
        mentions_changed |= inline_decoration(&e.slot) && e.hidden != hidden;
        e.hidden = hidden;
    }
    recompute_active_slots(&reg);
    publish_changes(reg, changed);
    crate::plugin_api::chat_buttons::sync_menu();
    if rail_changed {
        super::server_list::redraw();
    }
    if redraw {
        crate::components::gpui::redraw_workspace();
    }
    if shortcut_changed {
        shortcuts_changed();
    } else if mentions_changed {
        super::message_decorations::request_redraw();
    }
}

pub fn set_hidden(slot: &str, owner: &str, id: &str, hidden: bool) {
    crate::api::settings_model::set(&hidden_key(slot, owner, id), hidden);
    // The switch stands for all of a plugin's buttons, so it follows a single one and otherwise only lets go.
    let only = REGISTRY
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|e| e.slot == slot && e.owner == owner)
        .take(2)
        .count()
        == 1;
    for name in [owner, id] {
        if let Some(key) = equicord_switch(slot, name)
            && (only && name == owner || !hidden && switched_off(slot, name))
        {
            crate::api::settings_model::set(&key, !hidden);
        }
    }
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let mut factory_changed = false;
    let mut rail_changed = false;
    let mut redraw = profile_action(slot) || matches!(slot, "chat_panel" | "add_friend" | "inbox_tab");
    let mut changed = 0;
    for e in reg.iter_mut() {
        if e.slot == slot && e.owner == owner && e.id == id {
            #[cfg(all(windows, target_arch = "x86_64"))]
            if hidden && !e.hidden {
                super::message_decorations::press::removed(e);
            }
            factory_changed |= e.hidden != hidden && super::message_accessories::is_factory(e);
            rail_changed |= slot == "server_list" && e.hidden != hidden;
            redraw |= e.hidden != hidden && renew_recorder(slot, &mut e.meta);
            if e.hidden != hidden {
                changed |= changed_slot(slot, &e.target);
            }
            e.hidden = hidden;
        }
    }
    recompute_active_slots(&reg);
    publish_changes(reg, changed);
    if slot == "chat_button" {
        crate::plugin_api::chat_buttons::sync_menu();
    }
    if rail_changed {
        super::server_list::redraw();
    }
    if redraw {
        crate::components::gpui::redraw_workspace();
    }
    if slot == "spoiler_shortcut" {
        shortcuts_changed();
    }
    if message_slot(slot) || factory_changed {
        redraw_accessories(factory_changed);
    }
}

pub fn all_entries() -> Vec<ExtensionEntry> {
    REGISTRY.read().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn has_visible_slot(slot: &str) -> bool {
    ACTIVE_SLOTS.load(Ordering::Acquire) & slot_bit(slot) != 0
}

pub fn visible_for_slot(slot: &str) -> Vec<ExtensionEntry> {
    let [found] = visible_matching([slot], |_| true);
    found
}

/// The visible entries of `slot`, lowest `priority` first, ties in registry order.
pub fn visible_by_priority(slot: &str) -> Vec<ExtensionEntry> {
    let mut entries = visible_for_slot(slot);
    entries.sort_by(compare_priority);
    entries
}

fn compare_priority(a: &ExtensionEntry, b: &ExtensionEntry) -> std::cmp::Ordering {
    let priority = |entry: &ExtensionEntry| entry.meta["priority"].as_f64().unwrap_or(0.0);
    priority(a).total_cmp(&priority(b))
}

// The callback runs under the registry read lock. Keep rendering and plugin calls outside it.
pub(crate) fn with_visible_slot<T: Default>(
    slot: &str,
    read: impl FnOnce(&mut dyn Iterator<Item = &ExtensionEntry>) -> T,
) -> T {
    if !has_visible_slot(slot) {
        return T::default();
    }
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    read(&mut reg.iter().filter(|entry| !entry.hidden && entry.slot == slot))
}

pub(crate) fn visible_at_priority(slot: &str, index: usize) -> Option<ExtensionEntry> {
    with_visible_slot(slot, |entries| {
        let mut entries: Vec<_> = entries.collect();
        entries.sort_by(|a, b| compare_priority(a, b));
        entries.get(index).copied().cloned()
    })
}

/// Keep the picker revision, source names and selected item list from a
/// single registry read. The callback must not re-enter the registry or GPUI.
pub(crate) fn with_expression_entries<T>(channel: Option<u64>, read: impl FnOnce(u64, &[&ExtensionEntry]) -> T) -> T {
    with_picker_entries("expression_picker", channel, read)
}

pub(crate) fn with_picker_entries<T>(
    slot: &str,
    channel: Option<u64>,
    read: impl FnOnce(u64, &[&ExtensionEntry]) -> T,
) -> T {
    let channel = channel.map(|id| id.to_string());
    let registry = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let entries: Vec<_> = registry
        .iter()
        .filter(|entry| {
            !entry.hidden
                && entry.slot == slot
                && (entry.target.is_empty() || Some(entry.target.as_str()) == channel.as_deref())
        })
        .collect();
    read(picker_revision(slot), &entries)
}

pub(crate) fn dispatch_picker(entry: &ExtensionEntry, account: u64, payload: Value) {
    let Some(instance) = entry.meta[PICKER_INSTANCE].as_u64() else {
        return;
    };
    crate::bridge::dispatch_account_event("equicord:extension-action", json!([instance, payload]), account);
}

pub(crate) fn picker_delivery(event: &str, data: String) -> Option<String> {
    if event != "equicord:extension-action" || !data.starts_with('[') {
        return Some(data);
    }
    let (instance, payload): (u64, Value) = serde_json::from_str(&data).ok()?;
    let slot = payload["slot"].as_str().filter(|slot| picker(slot))?;
    let target = payload["target"].as_str()?;
    if !target.is_empty() && payload["channelId"] != target {
        return None;
    }
    let valid = REGISTRY.read().unwrap_or_else(|e| e.into_inner()).iter().any(|entry| {
        !entry.hidden
            && entry.slot == slot
            && entry.target == target
            && payload["owner"] == entry.owner
            && payload["id"] == entry.id
            && entry.meta[PICKER_INSTANCE] == instance
    });
    valid.then(|| payload.to_string())
}

/// Read a small value without cloning every picker item during layout.
/// The callback runs under the registry read lock and must not re-enter it.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn with_visible_meta<T>(
    slot: &str,
    owner: &str,
    id: &str,
    read: impl FnOnce(&Value) -> Option<T>,
) -> Option<T> {
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let entry = reg
        .iter()
        .find(|e| !e.hidden && e.slot == slot && e.owner == owner && e.id == id)?;
    read(&entry.meta)
}

/// The visible entries of each of `slots` that pass `keep`, in registry order, from one registry read.
/// `keep` runs under the read lock, so it must not call back into the registry or into Phoenix.
pub fn visible_matching<const N: usize>(
    slots: [&str; N],
    keep: impl Fn(&ExtensionEntry) -> bool,
) -> [Vec<ExtensionEntry>; N] {
    let mut found = std::array::from_fn(|_| Vec::new());
    if !slots.iter().any(|slot| has_visible_slot(slot)) {
        return found;
    }
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    for entry in reg.iter().filter(|e| !e.hidden) {
        if let Some(index) = slots.iter().position(|slot| entry.slot == *slot)
            && keep(entry)
        {
            found[index].push(entry.clone());
        }
    }
    found
}

/// Extract a trailing 17..=20-digit Discord snowflake from an extension `id` such as
/// `"songlink-123456789012345678"` or `"translation:123456789012345678"`.
pub fn trailing_snowflake(id: &str) -> Option<&str> {
    let sep = id.rfind(['-', ':', '/'])?;
    let suffix = &id[sep + 1..];
    if (17..=20).contains(&suffix.len()) && suffix.bytes().all(|b| b.is_ascii_digit()) {
        Some(suffix)
    } else {
        None
    }
}

/// Returns `true` when an extension entry applies to the given entity context.
///
/// Entries scoped via `entry.target`, `meta.messageId`, `meta.userId`, `meta.channelId`,
/// `meta.guildId`, or a trailing snowflake in `entry.id` only match rows/views carrying
/// that entity ID; unscoped global entries match everywhere.
pub fn entry_matches_context(entry: &ExtensionEntry, msg_id: &str, ch_id: &str, guild_id: &str, user_id: &str) -> bool {
    let matches_any = |needle: &str| {
        (!msg_id.is_empty() && needle == msg_id)
            || (!ch_id.is_empty() && needle == ch_id)
            || (!guild_id.is_empty() && needle == guild_id)
            || (!user_id.is_empty() && needle == user_id)
    };
    let target = entry.target.trim();
    if !target.is_empty() {
        return matches_any(target);
    }
    if let Some(mid) = entry.meta["messageId"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return !msg_id.is_empty() && mid == msg_id;
    }
    if let Some(uid) = entry.meta["userId"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return !user_id.is_empty() && uid == user_id;
    }
    if let Some(cid) = entry.meta["channelId"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return !ch_id.is_empty() && cid == ch_id;
    }
    if let Some(gid) = entry.meta["guildId"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return !guild_id.is_empty() && gid == guild_id;
    }
    if let Some(sf) = trailing_snowflake(&entry.id) {
        return matches_any(sf);
    }
    true
}

// Rules can include literal source text, even for a preview that was never
// placed in the message store. Only the registering plugin can inspect it.
fn exported_to(entry: &ExtensionEntry, owner: Option<&str>) -> bool {
    use super::message_accessories::{ACCESSORY, DECORATION, POPOVER};

    let row = matches!(entry.slot.as_str(), ACCESSORY | DECORATION | POPOVER);
    if owner == Some(entry.owner.as_str()) || !row && !message_rule(&entry.slot) {
        return true;
    }
    ![
        Some(entry.target.as_str()),
        entry.meta["messageId"].as_str(),
        entry.meta["targetMessageId"].as_str(),
        trailing_snowflake(&entry.id),
    ]
    .into_iter()
    .flatten()
    .filter_map(|id| id.trim().parse().ok())
    .any(crate::api::gateway::private_preview)
}

#[cfg(test)]
pub fn list(slot: Option<&str>, target: Option<&str>) -> Value {
    list_for(None, slot, target)
}

pub(crate) fn list_for(owner: Option<&str>, slot: Option<&str>, target: Option<&str>) -> Value {
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let items: Vec<Value> = reg
        .iter()
        .filter(|e| slot.is_none_or(|s| e.slot == s))
        .filter(|e| target.filter(|t| !t.is_empty()).is_none_or(|t| e.target == t))
        .filter(|e| exported_to(e, owner))
        .map(|e| {
            let mut item = json!({
                "slot": e.slot,
                "target": e.target,
                "id": e.id,
                "owner": e.owner,
                "meta": e.meta,
                "hidden": e.hidden,
            });
            if (e.slot == "server_list" || picker(&e.slot))
                && let Some(meta) = item["meta"].as_object_mut()
            {
                meta.remove(if e.slot == "server_list" {
                    BADGE_INSTANCE
                } else {
                    PICKER_INSTANCE
                });
            }
            item
        })
        .collect();
    Value::Array(items)
}

pub fn counts() -> Value {
    counts_for(None)
}

pub(crate) fn counts_for(owner: Option<&str>) -> Value {
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let mut map = BTreeMap::<String, usize>::new();
    for e in reg.iter().filter(|e| exported_to(e, owner)) {
        *map.entry(e.slot.clone()).or_insert(0) += 1;
    }
    json!(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Registered(&'static str);

    impl Drop for Registered {
        fn drop(&mut self) {
            set_hidden("chat_button", self.0, "silent-btn", false);
            clear_owner(self.0);
        }
    }

    #[test]
    fn picker_delivery_follows_registration_across_updates_and_expires_on_replacement() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let owner = "PickerDeliveryTest";
        let target = "123456789012345678";
        let id = "search";
        let event = "equicord:extension-action";
        for slot in ["gif_picker", "expression_picker"] {
            let add = || register(owner, slot, target, id, json!({})).unwrap();
            add();
            let payload =
                json!({"slot":slot,"owner":owner,"id":id,"target":target,"channelId":target,"action":"query"});
            let queued = with_picker_entries(slot, target.parse().ok(), |_, entries| {
                let entry = entries.iter().find(|entry| entry.owner == owner).unwrap();
                json!([entry.meta[PICKER_INSTANCE], payload]).to_string()
            });
            let deliver = || picker_delivery(event, queued.clone());
            assert!(update(owner, slot, target, id, json!({"items":[]})));
            assert!(!update(owner, slot, target, id, json!({(PICKER_INSTANCE):1})));
            assert_eq!(deliver(), Some(payload.to_string()));
            assert!(!list(Some(slot), Some(target)).to_string().contains(PICKER_INSTANCE));
            set_hidden(slot, owner, id, true);
            assert_eq!(deliver(), None);
            set_hidden(slot, owner, id, false);
            add();
            assert_eq!(deliver(), None);
            clear_owner(owner);
            assert_eq!(deliver(), None);
        }
    }

    #[test]
    fn picker_tiles_expire_on_provider_replacement_updates_visibility_and_unload() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let owner = "PickerRegistrationTest";
        let expressions = "expression_picker";
        let gifs = "gif_picker";
        let id = "saved";
        let add = |slot| register(owner, slot, "", id, json!({})).unwrap();
        add(expressions);
        add(gifs);
        let first = picker_revision(expressions);
        let child = picker_revision(gifs);
        add(expressions);
        assert_ne!(picker_revision(expressions), first);
        let replaced = picker_revision(expressions);
        assert!(update(owner, expressions, "", id, json!({ "items": [] })));
        assert_ne!(picker_revision(expressions), replaced);
        let visible = picker_revision(expressions);
        set_hidden(expressions, owner, id, true);
        assert_ne!(picker_revision(expressions), visible);
        let hidden = picker_revision(expressions);
        set_hidden(expressions, owner, id, false);
        assert_ne!(picker_revision(expressions), hidden);
        let shown = picker_revision(expressions);
        assert_eq!(picker_revision(gifs), child);
        assert!(unregister(owner, gifs, "", id));
        assert_ne!(picker_revision(gifs), child);
        assert_eq!(picker_revision(expressions), shown);
        clear_owner(owner);
        assert_ne!(picker_revision(expressions), shown);
    }

    #[test]
    fn one_read_of_several_slots_finds_the_visible_entries_of_each() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let owner = "ExtMatchPlugin";
        for (slot, id) in [
            ("message_decoration", "keep-a"),
            ("nickname_icon", "keep-b"),
            ("message_decoration", "drop-c"),
            ("message_popover", "keep-d"),
            ("chat_button", "keep-e"),
            ("message_decoration", "keep-f"),
        ] {
            register(owner, slot, "", id, json!({})).unwrap();
        }
        set_hidden("message_decoration", owner, "keep-f", true);
        let slots = [
            "message_decoration",
            "nickname_icon",
            "message_accessory",
            "message_popover",
        ];
        let keep = |e: &ExtensionEntry| e.owner == owner && e.id.starts_with("keep");
        let names = |entries: &[ExtensionEntry]| entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>();

        let found = visible_matching(slots, keep);
        assert_eq!(names(&found[0]), ["keep-a"]);
        assert_eq!(names(&found[1]), ["keep-b"]);
        assert!(found[2].is_empty());
        assert_eq!(names(&found[3]), ["keep-d"]);

        set_hidden("message_decoration", owner, "keep-f", false);
        clear_owner(owner);
        assert!(visible_matching(slots, keep).iter().all(Vec::is_empty));
    }

    #[test]
    fn user_area_entries_come_lowest_priority_first_with_ties_in_registry_order() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let owner = "ExtPriorityPlugin";
        for (id, meta) in [
            ("right", json!({ "priority": 30 })),
            ("first-zero", json!({})),
            ("left", json!({ "priority": -5 })),
            ("second-zero", json!({ "priority": 0 })),
        ] {
            register(owner, "user_area", "", id, meta).unwrap();
        }
        let entries = visible_by_priority("user_area");
        assert_eq!(with_visible_slot("user_area", |rows| rows.count()), entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let selected = visible_at_priority("user_area", index).unwrap();
            assert_eq!((selected.owner, selected.id), (entry.owner.clone(), entry.id.clone()));
        }
        assert!(visible_at_priority("user_area", entries.len()).is_none());
        let order: Vec<String> = entries.into_iter().filter(|e| e.owner == owner).map(|e| e.id).collect();
        clear_owner(owner);
        assert_eq!(order, ["left", "first-zero", "second-zero", "right"]);
    }

    #[test]
    fn registers_queries_and_cleans_up_ui_extensions() {
        let _home = crate::api::settings_model::tests::Home::new("extensions");
        let _registered = Registered("ExtTestPlugin");
        register(
            "ExtTestPlugin",
            "context_menu",
            "message",
            "copy-raw",
            json!({ "label": "Copy Raw JSON" }),
        )
        .unwrap();
        register(
            "ExtTestPlugin",
            "chat_button",
            "",
            "silent-btn",
            json!({ "label": "Silent", "icon": "icons/BellSlash.svg" }),
        )
        .unwrap();
        assert!(register("ExtTestPlugin", "invalid_slot", "", "x", json!({})).is_err());

        let menus = list(Some("context_menu"), Some("message"));
        assert!(
            menus
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["id"] == "copy-raw" && v["owner"] == "ExtTestPlugin")
        );
        let buttons = list(Some("chat_button"), None);
        assert!(
            buttons
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["id"] == "silent-btn" && v["hidden"] == false)
        );

        assert!(update(
            "ExtTestPlugin",
            "chat_button",
            "",
            "silent-btn",
            json!({ "label": "Silent: ON", "text": "ON" })
        ));
        let updated = list(Some("chat_button"), None);
        assert!(updated.as_array().unwrap().iter().any(|v| {
            v["id"] == "silent-btn" && v["meta"]["label"] == "Silent: ON" && v["meta"]["icon"] == "icons/BellSlash.svg"
        }));

        set_hidden("chat_button", "ExtTestPlugin", "silent-btn", true);
        assert!(is_hidden("chat_button", "ExtTestPlugin", "silent-btn"));
        let buttons_hidden = list(Some("chat_button"), None);
        assert!(
            buttons_hidden
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["id"] == "silent-btn" && v["hidden"] == true)
        );
        set_hidden("chat_button", "ExtTestPlugin", "silent-btn", false);

        clear_owner("ExtTestPlugin");
        assert!(
            list(None, None)
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v["owner"] != "ExtTestPlugin")
        );
    }

    #[test]
    fn a_message_menu_in_another_pane_does_not_move_the_active_channel() {
        let _home = crate::api::settings_model::tests::Home::new("message-menu-channel");
        assert!(!is_snowflake(0));
        assert!(!is_snowflake(12345));
        assert!(!is_snowflake(u64::MAX));
        assert!(is_snowflake(123456789012345678));
        record_profile_user(848339671629299742);
        record_active_channel(523456789012345678);
        record_active_guild(423456789012345678);
        record_hovered_message(223456789012345678, 323456789012345678);
        let ctx = live_context();
        assert_eq!(ctx.user_id, 848339671629299742);
        assert_eq!(ctx.message_id, 0);
        assert_eq!(ctx.channel_id, 523456789012345678);
        assert_eq!(ctx.guild_id, 423456789012345678);
        let row = message_context();
        assert_eq!(row.message_id, 223456789012345678);
        assert_eq!(row.channel_id, 323456789012345678);
        assert_eq!(row.guild_id, 0);
        assert_eq!(row.user_id, 0);
        record_active_channel(623456789012345678);
        assert_eq!(message_context().message_id, 0);
        record_hovered_message(223456789012345678, 323456789012345678);
        super::super::message_decorations::remember_rendered(323456789012345678, 223456789012345678);
        clear_message_context();
        assert!(!super::super::message_decorations::was_rendered(
            323456789012345678,
            223456789012345678,
        ));
        assert_eq!(message_context().channel_id, 0);
        assert_eq!(live_context().channel_id, 0);
    }

    #[test]
    fn equicords_ui_element_switch_hides_a_button() {
        let _home = crate::api::settings_model::tests::Home::new("ui-elements");
        let key = "uiElements.chatBarButtons.ExtUiPlugin.enabled";
        crate::api::settings_model::put(key, Value::Bool(false));
        register("ExtUiPlugin", "chat_button", "", "one", Value::Null).unwrap();
        let shown = || visible_for_slot("chat_button").iter().any(|e| e.owner == "ExtUiPlugin");
        assert!(!shown());
        set_hidden("chat_button", "ExtUiPlugin", "one", false);
        assert!(shown());
        assert_eq!(crate::api::settings_model::value(key), Some(Value::Bool(true)));
        crate::api::settings_model::put(key, Value::Bool(false));
        on_setting_changed(key);
        assert!(!shown());
        clear_owner("ExtUiPlugin");
    }
}
