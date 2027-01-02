import { addContextMenuItem } from "@api/ContextMenu";
import { isPluginEnabled } from "@api/PluginManager";
import { addMessagePopoverButton } from "@api/MessagePopover";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, migratePluginSettings, Settings } from "@api/Settings";
import { ChannelStore, FrecencyStore, GuildStore, MessageStore, PermissionStore, UserStore } from "@api/Stores";
import { Devs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    customOrder: {
        type: OptionType.STRING,
        description: "Ordered quick reaction emoji",
        default: "",
        hidden: true,
    },
    reactionCount: {
        onChange() { if (active) void refreshButtons(); },
        description: "Number of reactions (0-42)",
        type: OptionType.NUMBER,
        default: 5,
        min: 0,
        max: 42,
    },
    frequentEmojis: {
        onChange() { if (active) void refreshButtons(); },
        description: "Use frequently used emojis instead of favorite emojis",
        type: OptionType.BOOLEAN,
        default: true,
    },
    rows: {
        description: "Rows of quick reactions to display",
        type: OptionType.SLIDER,
        default: 2,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        stickToMarkers: true,
    },
    columns: {
        onChange() { if (active) void refreshButtons(); },
        description: "Columns of quick reactions to display",
        type: OptionType.SLIDER,
        default: 4,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        stickToMarkers: true,
    },
    compactMode: {
        description: "Scales the buttons to 75% of their original scale, whilst increasing the inner emoji to 125% scale. Emojis will be 93.75% of the original size. Recommended to have a minimum of 5 columns",
        type: OptionType.BOOLEAN,
        default: false,
    },
    scroll: {
        description: "Enable scrolling the list of emojis",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

migratePluginSettings("MoreQuickReactions", "BetterQuickReact");

let picker: Equicord.CustomModalHandle | undefined;
let removeMenu: (() => void) | undefined;
const usage = new Map<string, number>();
let generation = 0;

type Tile = { label: string; value: string; image?: string; };
function tile(value: string): Tile | undefined {
    const custom = /^(\w{1,64}):(\d{1,22})$/.exec(value);
    if (custom) return { label: ":" + custom[1] + ":", value, image: "https://cdn.discordapp.com/emojis/" + custom[2] + ".png" };
    if (value.length <= 48 && /^(?:[\p{Regional_Indicator}]{2}|[#*0-9]\uFE0F?\u20E3|\p{Extended_Pictographic}(?:\p{Emoji_Modifier}|\uFE0F|\u200D\p{Extended_Pictographic})*)$/u.test(value)) return { label: value, value };
}

function emojiChoices(data?: Equicord.FrecencySettings): Tile[] {
    if (settings.store.customOrder) return settings.store.customOrder.split(" ").flatMap(v => tile(v) ?? []).slice(0, 42);
    if (!data && !usage.size) return [];
    const ranked = (items: Record<string, { totalUses: number }> = {}) =>
        Object.keys(items).sort((a, b) => items[b].totalUses - items[a].totalUses);
    const frequent = [
        ...[...usage.keys()].sort((a, b) => usage.get(b)! - usage.get(a)!),
        ...ranked(data?.emojiReactionFrecency?.emojis), ...ranked(data?.emojiFrecency?.emojis),
    ];
    const favorites = data?.favoriteEmojis?.emojis ?? [];
    const keys = new Set(settings.store.frequentEmojis ? frequent : [...favorites, ...frequent]);
    const custom = new Map<string, string>();
    if ([...keys].some(key => /^\d+$/.test(key))) {
        for (const guild of GuildStore.getGuilds()) {
            for (const emoji of guild.emojis ?? []) {
                if (emoji.name && emoji.available !== false && keys.has(emoji.id)) custom.set(emoji.id, emoji.name);
            }
        }
    }
    const items: { label: string; value: string; image?: string; }[] = [];
    for (const key of keys) {
        const name = custom.get(key);
        const item = tile(name ? name + ":" + key : key);
        if (item && !items.some(existing => existing.value === item.value)) items.push(item);
        if (items.length >= settings.store.reactionCount) break;
    }
    return items;
}

let revision = 0;
let retry: ReturnType<typeof setTimeout> | undefined;
let startupRefresh: ReturnType<typeof setTimeout> | undefined;
let active = false;
const buttons: (() => void)[] = [];
const pendingClicks = new Set<string>();

async function refreshButtons(attempt = 0) {
    clearTimeout(retry);
    const token = ++revision;
    if (!settings.store.reactionCount) {
        for (const remove of buttons.splice(0)) remove();
        return;
    }
    let choices = emojiChoices(FrecencyStore.getCurrentValue());
    if (!settings.store.customOrder && !choices.length) {
        choices = emojiChoices(await FrecencyStore.load().catch(() => undefined));
    }
    if (!active || token !== revision) return;
    if (!settings.store.customOrder && !choices.length && attempt < 3) {
        retry = setTimeout(() => void refreshButtons(attempt + 1), 1500 * (attempt + 1));
        return;
    }
    for (const remove of buttons.splice(0)) remove();
    for (const [i, { label, value, image }] of choices.slice(0, Math.min(settings.store.reactionCount, settings.store.columns)).entries()) {
        buttons.push(addMessagePopoverButton("quick-react-" + i, {
            label, tooltip: label, image, reactionEmoji: true,
            onClick({ channelId, messageId }) {
                if (channelId && messageId) void react(channelId, messageId, value, false);
            },
        }));
    }
}

async function react(channelId: string, messageId: string, value: string, burst: boolean) {
    const channel = ChannelStore.getChannel(channelId);
    const message = MessageStore.getMessage(channelId, messageId);
    if (!active || !channel || message?.deleted) return;
    const existing = message?.reactions?.find(({ emoji }: { emoji: { id?: string; name: string; }; }) =>
        (emoji.id ? emoji.name + ":" + emoji.id : emoji.name) === value);
    if (!existing && channel.guild_id && !PermissionStore.can(PermissionsBits.ADD_REACTIONS, channel)) {
        showToast?.("You can't add reactions here.", "danger");
        return;
    }
    const path = "/channels/" + channelId + "/messages/" + messageId + "/reactions/" + encodeURIComponent(value);
    if (pendingClicks.has(path)) return;
    pendingClicks.add(path);
    try {
        if (burst ? existing?.me_burst : existing?.me) await RestAPI.del(path + (burst ? "/1/@me" : "/@me"));
        else await RestAPI.put(path + (burst ? "/@me?type=1" : "/@me"));
    } catch {
        if (active) showToast?.("Could not update the reaction.", "danger");
    } finally {
        pendingClicks.delete(path);
    }
}

async function openReactions(channelId: string, messageId: string) {
    const token = ++generation;
    const { columns, rows, compactMode, scroll, reactionCount: count } = settings.store;
    if (count < 1 || MessageStore.getMessage(channelId, messageId)?.deleted) return;
    const channel = ChannelStore.getChannel(channelId);
    if (!channel || (channel.guild_id && !PermissionStore.can(PermissionsBits.READ_MESSAGE_HISTORY, channel))) return;
    const data = settings.store.customOrder ? undefined
        : FrecencyStore.getCurrentValue() ?? await FrecencyStore.load().catch(() => undefined);
    if (!active || token !== generation) return;
    const choices = emojiChoices(data);
    if (!choices.length) return;
    const width = Math.max(1, Math.min(12, Math.floor(columns)));
    const height = Math.max(1, Math.min(16, Math.floor(rows)));
    const emojis = choices.slice(0, scroll ? count : Math.min(count, width * height));
    const children: Equicord.UiNode[] = [];
    const gap = compactMode ? 2 : 6;
    for (let i = 0; i < emojis.length; i += width) {
        children.push({
            type: "row", gap,
            children: emojis.slice(i, i + width).map(({ label, image }, j) => {
                const action = "pick-" + (i + j);
                return {
                    type: "button", id: action, action, label: image ? "" : label, image,
                    imageSize: compactMode ? 18 : 20, tooltip: label, size: compactMode ? "small" : "medium",
                };
            }),
        });
    }
    picker?.close();
    const canBurst = isPluginEnabled("SuperReactionTweaks") && Number(UserStore.getCurrentUser()?.premium_type ?? 0) > 0;
    let burst = canBurst && (Settings.plugins.SuperReactionTweaks?.superReactByDefault ?? true);
    const grid: Equicord.UiNode = scroll && children.length > height
        ? { type: "scroll", height: height * (compactMode ? 30 : 42), gap, children }
        : { type: "stack", gap, children };
    const modal = picker = openModal({
        title: "Quick Reactions",
        body: canBurst ? {
            type: "stack", gap, children: [
                { type: "switch", id: "burst", label: "Super Reaction", value: burst, action: "burst" },
                grid,
            ],
        } : grid,
        onAction(action, value) {
            if (picker !== modal) return;
            if (canBurst && action === "burst") {
                burst = value === "true";
                return;
            }
            if (!action.startsWith("pick-")) return;
            const emoji = emojis[Number(action.slice(5))];
            if (!emoji) return;
            modal.close();
            void react(channelId, messageId, emoji.value, burst);
        },
        onClose() { if (picker === modal) picker = undefined; },
    });
}

function openPicker() {
    generation++;
    picker?.close();
    picker = undefined;
    let choices: ReturnType<typeof emojiChoices> = [];
    let adding = false;
    let selected = -1;
    let held = -1;
    let target = -1;
    let query = "";
    let suggestions: Tile[] = [];
    const { compactMode } = settings.store;
    const side = compactMode ? 34 : 40;
    const cols = Math.max(1, Math.min(6, Math.floor(settings.store.columns) || 1));
    const button = (action: string, label: string, disabled = false, primary = false): Equicord.UiNode =>
        ({ type: "button", id: action, label, action, disabled, variant: primary ? "primary" : "secondary" });
    function move(from: number, to: number) {
        if (!choices[from] || !choices[to]) return;
        choices.splice(to, 0, ...choices.splice(from, 1));
        selected = to;
    }
    function draw() {
        const children: Equicord.UiNode[] = [];
        {
            const grid: Equicord.UiNode[] = [];
            const display = choices.slice();
            if (held >= 0 && target >= 0) display.splice(target, 0, ...display.splice(held, 1));
            for (let i = 0; i < display.length; i += cols) {
                grid.push({ type: "row", gap: 0, height: side, children: display.slice(i, i + cols).map(({ label, image }, j): Equicord.UiNode => {
                    const picked = i + j === target && held >= 0;
                    const size = picked ? 29 : 21;
                    return { type: "stack", width: side, height: side, align: "center", justify: "center", radius: 8,
                        background: picked ? "brand" : held < 0 && i + j === selected ? "#505366" : "#303238",
                        children: [image ? { type: "image", src: image, size } : { type: "text", text: label, size }] };
                }) });
            }
            if (grid.length) children.push({ type: "stack", dragGrid: true, width: cols * side, height: side * grid.length, gap: 0, children: grid });
            if (selected >= 0 && held < 0) children.push({ type: "row", children: [button("remove", "Remove")] });
        }
        if (adding) {
            const input = query.trim();
            const q = input.toLowerCase().replace(/^:|:$/g, "");
            const used = new Set(choices.map(choice => choice.value.split(":").at(-1)));
            suggestions = [];
            const offer = (item?: Tile) => {
                const key = item?.value.split(":").at(-1);
                if (!item || !key || used.has(key)) return;
                used.add(key);
                suggestions.push(item);
            };
            children.push({
                type: "input", id: "emoji-query", action: "query", value: query,
                placeholder: "Search emoji or paste an ID",
            });
            if (q) {
                const tag = /^<a?:(\w+):(\d+)>$/.exec(input);
                const id = /^\d{17,22}$/.test(input) ? input : undefined;
                offer(tile(tag ? tag[1] + ":" + tag[2] : input));
                if (!tag && !id) {
                    for (const emoji of equicord.native.searchEmoji?.(q) ?? []) {
                        if (suggestions.length >= 18) break;
                        offer(tile(emoji));
                    }
                }
                for (const guild of GuildStore.getGuilds()) {
                    if (suggestions.length >= 18) break;
                    for (const emoji of guild.emojis ?? []) {
                        if (suggestions.length >= 18) break;
                        if (emoji.available !== false && (id ? emoji.id === id : emoji.name?.toLowerCase().includes(q))) {
                            offer(tile(emoji.name + ":" + emoji.id));
                        }
                    }
                }
                if (id && !suggestions.length) offer(tile("emoji:" + id));
                const lines: Equicord.UiNode[] = [];
                for (let i = 0; i < suggestions.length; i += cols) {
                    lines.push({
                        type: "row", height: side, minHeight: side, flexShrink: 0,
                        children: suggestions.slice(i, i + cols).map(({ label, image }, j) => ({
                            type: "stack", action: "add:" + (i + j), tooltip: label,
                            width: side, height: side, align: "center", justify: "center", radius: 6,
                            children: [image ? { type: "image", src: image, size: 22 } : { type: "text", text: label, size: 21 }],
                        })),
                    });
                }
                if (lines.length) children.push(...lines);
                else children.push({ type: "text", text: "No matching emoji", color: "muted" });
            }
        }
        modal.update({
            body: {
                type: "stack", width: 268, gap: 8, children,
                headerAction: choices.length < 42 ? { action: "add", label: adding ? "Close emoji search" : "Add emoji" } : undefined,
            },
        });
    }
    const modal = openModal({
        title: "Quick Reactions",
        size: "sm",
        body: { type: "stack", width: 268, children: [{ type: "text", text: "Loading emoji…" }] },
        onAction(action, value) {
            if (picker !== modal) return;
            let changed = false;
            if (action === "grid-pointer") {
                const [kind, sx, sy] = (value ?? "").split(",");
                const x = Math.max(0, Math.min(cols - 1, Math.floor(Number(sx) * cols)));
                const y = Math.max(0, Math.min(Math.ceil(choices.length / cols) - 1, Math.floor(Number(sy) * Math.ceil(choices.length / cols))));
                const pos = Math.min(choices.length - 1, x + y * cols);
                if (kind === "down") {
                    if (!choices[pos]) return;
                    held = target = selected = pos;
                } else if (held < 0) return;
                else if (kind === "drag") {
                    if (pos === target || !choices[pos]) return;
                    target = pos;
                } else if (kind === "up") {
                    const drop = choices[pos] ? pos : target;
                    changed = drop !== held;
                    move(held, drop);
                    held = target = -1;
                } else return;
            } else if (action === "add") adding = !adding;
            else if (action === "query") query = value ?? "";
            else if (action.startsWith("add:")) {
                const item = suggestions[Number(action.slice(4))];
                if (!item || choices.length >= 42 || choices.some(choice => choice.value === item.value)) return;
                selected = choices.push(item) - 1;
                adding = false;
                query = "";
                changed = true;
            } else if (action === "remove" && selected >= 0) {
                choices.splice(selected, 1);
                selected = -1;
                changed = true;
            } else return;
            if (changed) {
                settings.store.customOrder = choices.map(item => item.value).join(" ") || " ";
                void refreshButtons();
            }
            draw();
        },
        onClose() { if (picker === modal) picker = undefined; },
    });
    if (!modal.native) return;
    picker = modal;
    if (settings.store.customOrder) {
        choices = emojiChoices();
        draw();
        return;
    }
    void FrecencyStore.load().then(data => {
        if (picker !== modal) return;
        choices = emojiChoices(data);
        draw();
    }).catch(() => {
        if (picker === modal) draw();
    });
}

definePlugin({
    name: "MoreQuickReactions",
    description: "Improves the quick react buttons in the message context menu.",
    tags: ["Emotes", "Reactions", "Customisation", "Shortcuts"],
    authors: [Devs.Ven, Devs.Sqaaakoi, Devs.iamme],
    isVencord: true,
    isModified: true,
    settings,
    start() {
        active = true;
        removeMenu = addContextMenuItem("message", {
            id: "quick-reactions", label: "Quick Reactions",
            render: ({ messageId, channelId }) => messageId && channelId && settings.store.reactionCount > 0
                && !MessageStore.getMessage(channelId, messageId)?.deleted ? {} : null,
            onClick({ channelId, messageId }) {
                if (channelId && messageId) void openReactions(channelId, messageId);
            },
        });
        // READY can precede the guild emoji cache, even when frecency is populated.
        startupRefresh = setTimeout(() => { if (active) void refreshButtons(); }, 15000);
        void refreshButtons();
    },
    gateway: {
        READY() {
            generation++;
            usage.clear();
            picker?.close();
            picker = undefined;
            if (active) void refreshButtons();
        },
        MESSAGE_REACTION_ADD({ user_id, emoji }) {
            if (!user_id || user_id !== UserStore.getCurrentUser()?.id || !emoji?.name) return;
            const key = emoji.id ? emoji.name + ":" + emoji.id : emoji.name;
            if (!usage.has(key) && usage.size >= 200) usage.delete(usage.keys().next().value!);
            usage.set(key, (usage.get(key) ?? 0) + 1);
            if (active && settings.store.frequentEmojis && !settings.store.customOrder) void refreshButtons();
        },
        USER_SETTINGS_PROTO_UPDATE() { if (active) void refreshButtons(); },
    },
    contextMenus: {
        message(children, { channelId, messageId }) {
            if (!channelId || !messageId || settings.store.reactionCount <= 0) return;
            children.push({ id: "more-quick-reactions", label: "Edit Quick Reactions", onClick: () => openPicker() });
        },
    },
    stop() {
        active = false;
        generation++;
        removeMenu?.();
        removeMenu = undefined;
        usage.clear();
        clearTimeout(startupRefresh);
        clearTimeout(retry);
        revision++;
        for (const remove of buttons.splice(0)) remove();
        pendingClicks.clear();
        picker?.close();
        picker = undefined;
    },
});
