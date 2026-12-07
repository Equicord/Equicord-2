const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const PinOrder = {
    LastMessage: 0,
    Custom: 1,
} as const;

const DEFAULT_COLOR = 10070709;
const LEGACY_STORE_KEY = "PinDMs_pinnedChannels";

interface Category {
    id: string;
    name: string;
    color: number;
    collapsed?: boolean;
    channels: string[];
}

const cleanups: (() => void)[] = [];

const settings = definePluginSettings({
    pinOrder: {
        type: OptionType.SELECT,
        description: "Which order should pinned DMs be displayed in?",
        options: [
            { label: "Most recent message", value: PinOrder.LastMessage, default: true },
            { label: "Custom (right click channels to reorder)", value: PinOrder.Custom },
        ],
    },
    canCollapseDmSection: {
        type: OptionType.BOOLEAN,
        description: "Allow uncategorised DMs section to be collapsable",
        default: false,
    },
    dmSectionCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Collapse DM section",
        default: false,
        hidden: true,
    },
    friendsSidebarGroupDms: {
        type: OptionType.BOOLEAN,
        description: "Show pinned group DMs in the friends sidebar.",
        default: true,
    },
    userBasedCategoryList: {
        type: OptionType.CUSTOM,
        default: {} as Record<string, Category[]>,
        description: "",
    },
});

function currentUserId(): string {
    return String(stores.me()?.id || "default");
}

function getCategories(): Category[] {
    const map = settings.store.userBasedCategoryList;
    const list = map && typeof map === "object" ? map[currentUserId()] : undefined;
    return Array.isArray(list) ? list : [];
}

function saveCategories(categories: Category[]): void {
    const existing = settings.store.userBasedCategoryList;
    const base = existing && typeof existing === "object" ? existing : {};
    settings.store.userBasedCategoryList = {
        ...base,
        [currentUserId()]: categories.map(c => ({ ...c, channels: [...c.channels] })),
    };
}

function getAllPinnedIds(): string[] {
    return getCategories().flatMap(c => c.channels);
}

function isPinned(channelId: string): boolean {
    return getCategories().some(c => c.channels.includes(channelId));
}

function sortCategoryChannels(channels: string[]): string[] {
    if (settings.store.pinOrder !== PinOrder.LastMessage) return [...channels];
    return [...channels].sort((a, b) => {
        const lastA = stores.channel(a)?.last_message_id ?? "0";
        const lastB = stores.channel(b)?.last_message_id ?? "0";
        const bigA = /^\d+$/.test(String(lastA)) ? BigInt(lastA) : 0n;
        const bigB = /^\d+$/.test(String(lastB)) ? BigInt(lastB) : 0n;
        if (bigB > bigA) return 1;
        if (bigB < bigA) return -1;
        return 0;
    });
}

function ensureDefaultCategory(categories: Category[]): Category {
    if (categories.length > 0) return categories[0];
    const created: Category = {
        id: `cat-${Date.now()}`,
        name: "Pinned",
        color: DEFAULT_COLOR,
        collapsed: false,
        channels: [],
    };
    categories.push(created);
    return created;
}

function pinChannel(channelId: string, categoryName?: string): { pinned: boolean; total: number; categoryName: string; } {
    const categories = getCategories().map(c => ({ ...c, channels: [...c.channels] }));
    for (const c of categories) {
        c.channels = c.channels.filter(id => id !== channelId);
    }
    let target: Category | undefined;
    if (categoryName) {
        target = categories.find(c => c.name.toLowerCase() === categoryName.toLowerCase());
        if (!target) {
            target = {
                id: `cat-${Date.now()}-${categories.length + 1}`,
                name: categoryName,
                color: DEFAULT_COLOR,
                collapsed: false,
                channels: [],
            };
            categories.push(target);
        }
    } else {
        target = ensureDefaultCategory(categories);
    }
    target.channels.push(channelId);
    saveCategories(categories);
    return { pinned: true, total: categories.reduce((sum, c) => sum + c.channels.length, 0), categoryName: target.name };
}

function unpinChannel(channelId: string): { total: number; } {
    const categories = getCategories().map(c => ({
        ...c,
        channels: c.channels.filter(id => id !== channelId),
    }));
    saveCategories(categories);
    return { total: categories.reduce((sum, c) => sum + c.channels.length, 0) };
}

function togglePinChannel(channelId: string): { pinned: boolean; total: number; } {
    if (isPinned(channelId)) {
        const { total } = unpinChannel(channelId);
        return { pinned: false, total };
    }
    const { total } = pinChannel(channelId);
    return { pinned: true, total };
}

function moveChannel(channelId: string, direction: -1 | 1): boolean {
    const categories = getCategories().map(c => ({ ...c, channels: [...c.channels] }));
    const cat = categories.find(c => c.channels.includes(channelId));
    if (!cat) return false;
    const idx = cat.channels.indexOf(channelId);
    const nextIdx = idx + direction;
    if (nextIdx < 0 || nextIdx >= cat.channels.length) return false;
    [cat.channels[idx], cat.channels[nextIdx]] = [cat.channels[nextIdx], cat.channels[idx]];
    saveCategories(categories);
    return true;
}

function channelRecipientIds(ch: Record<string, any> | undefined): string[] {
    if (!ch) return [];
    if (Array.isArray(ch.recipient_ids)) return ch.recipient_ids.map(String);
    if (Array.isArray(ch.recipients)) {
        return ch.recipients
            .map((r: any) => (typeof r === "string" ? r : r?.id))
            .filter((id: unknown): id is string => typeof id === "string" || typeof id === "number")
            .map(String);
    }
    return [];
}

function findDmChannelForUser(userId: string): string | undefined {
    const dm = stores.channels().find(ch => Number(ch?.type) === 1 && channelRecipientIds(ch).includes(userId));
    return dm?.id ? String(dm.id) : undefined;
}

function handleGroupDmPin(event: Equicord.UiClickEvent) {
    const targetId = event.channelId;
    if (!targetId || Number(stores.channel(targetId)?.type) !== 3) {
        native.showToast?.("PinDMs: select a group DM channel.", "warning");
        return;
    }
    const { pinned: nowPinned, total } = togglePinChannel(targetId);
    const name = stores.channel(targetId)?.name || targetId;
    native.showToast?.(
        nowPinned
            ? `Pinned Group DM ${name} (${total} total).`
            : `Unpinned Group DM ${name} (${total} remaining).`,
        "success",
    );
}

definePlugin({
    name: "PinDMs",
    description: "Allows you to pin private channels to the top of your DM list. To pin/unpin or re-order pins, right click DMs",
    tags: ["Friends", "Organisation"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Syncxv", id: "549244932213309442" },
    ],
    settings,

    async start() {
        // Migrate legacy flat pin list into userBasedCategoryList if present.
        const saved = await dataStore.get<string[]>(LEGACY_STORE_KEY);
        if (Array.isArray(saved) && saved.length > 0 && getAllPinnedIds().length === 0) {
            const legacyIds = saved.filter(x => typeof x === "string");
            if (legacyIds.length > 0) {
                const categories = getCategories().map(c => ({ ...c, channels: [...c.channels] }));
                const cat = ensureDefaultCategory(categories);
                for (const id of legacyIds) {
                    if (!cat.channels.includes(id)) cat.channels.push(id);
                }
                saveCategories(categories);
                await dataStore.del(LEGACY_STORE_KEY);
            }
        }

        cleanups.push(
            ui.contextMenus.add("user-context", {
                icon: "icons/Pin.svg",
                id: "vc-pin-dm",
                label: "Pin / Unpin DM",
                onClick(event) {
                    const ch = event.channelId ? stores.channel(event.channelId) : undefined;
                    const isPrivate = ch && Number(ch.type) === 1 && event.userId && channelRecipientIds(ch).includes(event.userId);
                    const targetId = (isPrivate ? event.channelId : undefined)
                        || (event.userId ? findDmChannelForUser(event.userId) : undefined);
                    if (!targetId) {
                        native.showToast?.("PinDMs: no DM channel found for this user.", "warning");
                        return;
                    }
                    const { pinned: nowPinned, total } = togglePinChannel(targetId);
                    const user = event.userId ? stores.user(event.userId) : undefined;
                    const name = user?.username || stores.channel(targetId)?.name || targetId;
                    native.showToast?.(
                        nowPinned
                            ? `Pinned DM ${name} (${total} total).`
                            : `Unpinned DM ${name} (${total} remaining).`,
                        "success",
                    );
                },
            }),
            ui.contextMenus.add("gdm-context", {
                icon: "icons/Pin.svg",
                id: "vc-pin-gdm-context",
                label: "Pin / Unpin Group DM",
                onClick: handleGroupDmPin,
            }),
            ui.contextMenus.add("channel-context", {
                icon: "icons/Pin.svg",
                id: "vc-pin-gdm",
                label: "Pin / Unpin Group DM",
                onClick: handleGroupDmPin,
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "pindm",
            description: "Pin, unpin, reorder, categorize, or list pinned DM channels",
            usage: "/pindm [pin|unpin|list|up|down|category] [channelId|name]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const arg1 = ctx.args[1] || "";
                const arg2 = ctx.args.slice(2).join(" ").trim();
                const chId = arg1 || ctx.channelId;

                if (sub === "pin") {
                    const type = Number(stores.channel(chId)?.type);
                    if (type !== 1 && type !== 3) return { reply: "Select a DM or group DM channel." };
                    const { total, categoryName } = pinChannel(chId, arg2 || undefined);
                    messages.sendBotMessage(ctx.channelId, `Pinned DM channel ${chId} to "${categoryName}" (${total} total).`);
                } else if (sub === "unpin") {
                    const { total } = unpinChannel(chId);
                    messages.sendBotMessage(ctx.channelId, `Unpinned DM channel ${chId} (${total} remaining).`);
                } else if (sub === "up" || sub === "down") {
                    const moved = moveChannel(chId, sub === "up" ? -1 : 1);
                    messages.sendBotMessage(
                        ctx.channelId,
                        moved ? `Moved pinned DM ${chId} ${sub}.` : `Could not move DM ${chId} ${sub}.`,
                    );
                } else if (sub === "category") {
                    const action = arg1.toLowerCase();
                    const name = arg2;
                    const categories = getCategories().map(c => ({ ...c, channels: [...c.channels] }));
                    if (action === "add" && name) {
                        categories.push({ id: `cat-${Date.now()}`, name, color: DEFAULT_COLOR, collapsed: false, channels: [] });
                        saveCategories(categories);
                        messages.sendBotMessage(ctx.channelId, `Created pin category "${name}".`);
                    } else if (action === "delete" && name) {
                        const filtered = categories.filter(c => c.name.toLowerCase() !== name.toLowerCase());
                        saveCategories(filtered);
                        messages.sendBotMessage(ctx.channelId, `Removed pin category "${name}".`);
                    } else if (action === "collapse" && name) {
                        const cat = categories.find(c => c.name.toLowerCase() === name.toLowerCase());
                        if (cat) {
                            cat.collapsed = !cat.collapsed;
                            saveCategories(categories);
                            messages.sendBotMessage(ctx.channelId, `${cat.collapsed ? "Collapsed" : "Expanded"} category "${cat.name}".`);
                        } else {
                            messages.sendBotMessage(ctx.channelId, `Category "${name}" not found.`);
                        }
                    } else {
                        messages.sendBotMessage(ctx.channelId, "Usage: /pindm category <add|delete|collapse> <name>");
                    }
                } else {
                    const categories = getCategories().filter(c => c.channels.length > 0);
                    if (categories.length === 0) {
                        messages.sendBotMessage(ctx.channelId, "No pinned DMs.");
                    } else {
                        const lines = categories.map(cat => {
                            const list = sortCategoryChannels(cat.channels).map(id => {
                                const ch = stores.channel(id);
                                return ch?.name ? `#${ch.name} (${id})` : `<#${id}>`;
                            });
                            return `${cat.name}${cat.collapsed ? " [collapsed]" : ""}: ${list.join(", ")}`;
                        });
                        messages.sendBotMessage(ctx.channelId, `Pinned DMs — ${lines.join(" | ")}`);
                    }
                }
                return { cancel: true };
            },
        },
    ],
});
