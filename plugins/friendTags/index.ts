const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "FriendTags_tags";
let tagsMap: Record<string, string[]> = {};
let draftTag = "";

const settings = definePluginSettings({
    tagConfiguration: {
        type: OptionType.COMPONENT,
        description: "The tag configuration component",
        render(): Equicord.UiNode {
            const rows: Equicord.UiNode[] = Object.entries(tagsMap).map(([tag, ids]) => ({
                type: "row",
                gap: 8,
                children: [
                    { type: "text", text: `&${tag} (${ids.length})` },
                    { type: "button", id: `remove-${tag}`, label: "Remove", variant: "danger_secondary", action: `remove:${tag}` },
                ],
            }));
            return {
                type: "stack",
                gap: 8,
                children: [
                    ...rows,
                    { type: "input", id: "new-tag", value: draftTag, placeholder: "New tag name", action: "tag-name" },
                    { type: "button", id: "add-tag", label: "Add Tag", action: "add" },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "tag-name") {
                draftTag = value ?? "";
            } else if (action === "add") {
                const tag = normalizeTag(draftTag);
                if (!tag || Object.hasOwn(tagsMap, tag)) return;
                tagsMap[tag] = [];
                draftTag = "";
                void dataStore.set(STORE_KEY, tagsMap);
            } else if (action.startsWith("remove:")) {
                const tag = action.slice(7);
                if (!Object.hasOwn(tagsMap, tag)) return;
                ui.modals.confirm({
                    title: "Remove Tag",
                    body: `Remove &${tag} from all friends?`,
                    confirmText: "Remove Tag",
                    onConfirm() {
                        delete tagsMap[tag];
                        void dataStore.set(STORE_KEY, tagsMap);
                    },
                });
            }
        },
    },
});

function normalizeTag(raw: string): string {
    const tag = raw.trim().replace(/^&/, "").toLowerCase();
    return /^[a-z0-9_-]{1,32}$/.test(tag) && !Object.hasOwn(Object.prototype, tag) ? tag : "";
}

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "FriendTags",
    description: "Allows you to filter by custom tags in the quick switcher by starting a search with &",
    tags: ["Shortcuts"],
    authors: [{ name: "Samwich", id: "976176454511509554" }],
    settings,

    async start() {
        const saved = await dataStore.get<Record<string, string[]>>(STORE_KEY);
        if (saved && typeof saved === "object") tagsMap = { ...saved };
        removeMenu = ui.contextMenus.add("user-context", {
            icon: "icons/UserCheck.svg",
            id: "vc-friend-tags",
            label: "Manage Friend Tags",
            onClick(event) {
                const userId = event.userId;
                if (!userId) return;
                const user = stores.user(userId);
                const name = user?.global_name || user?.username || userId;
                const names = Object.keys(tagsMap);
                const requestedTag = normalizeTag(native.readClipboard?.() ?? "");
                const tag = Object.hasOwn(tagsMap, requestedTag) ? requestedTag : names.length === 1 ? names[0] : "";
                const assigned = Object.entries(tagsMap).filter(([, ids]) => ids.includes(userId)).map(([tag]) => `&${tag}`);
                if (!tag) {
                    const available = names.map(name => `&${name}`).join(", ") || "None";
                    ui.modals.alert(`Friend Tags — ${name}`, `Assigned: ${assigned.join(", ") || "None"}\nAvailable: ${available}\n\nCopy an existing tag name, then select Manage Friend Tags to toggle it.`);
                    return;
                }
                const remove = tagsMap[tag].includes(userId);
                ui.modals.confirm({
                    title: `Friend Tags — ${name}`,
                    body: remove ? `Remove &${tag} from ${name}?` : `Add &${tag} to ${name}?`,
                    confirmText: remove ? "Remove Tag" : "Add Tag",
                    onConfirm() {
                        if (!Object.hasOwn(tagsMap, tag)) return;
                        const members = new Set(tagsMap[tag]);
                        if (remove) members.delete(userId);
                        else members.add(userId);
                        tagsMap[tag] = [...members];
                        void dataStore.set(STORE_KEY, tagsMap);
                    },
                });
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "friendtag",
            description: "Add, remove, or search friends by custom tag",
            usage: "/friendtag <add|remove|find|list> [tag] [userId]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const tag = normalizeTag(ctx.args[1] ?? "");
                const userId = ctx.args[2]?.replace(/\D/g, "") || "";
                if (sub === "add" && tag && userId) {
                    const list = tagsMap[tag] ?? [];
                    if (!list.includes(userId)) list.push(userId);
                    tagsMap[tag] = list;
                    void dataStore.set(STORE_KEY, tagsMap);
                    messages.sendBotMessage(ctx.channelId, `Tagged user ${userId} with &${tag}.`);
                } else if (sub === "remove" && tag && userId) {
                    tagsMap[tag] = (tagsMap[tag] ?? []).filter(id => id !== userId);
                    void dataStore.set(STORE_KEY, tagsMap);
                    messages.sendBotMessage(ctx.channelId, `Removed &${tag} from user ${userId}.`);
                } else if (sub === "find" && tag) {
                    const ids = tagsMap[tag] ?? [];
                    const names = ids.map(id => stores.user(id)?.username || id);
                    messages.sendBotMessage(ctx.channelId, names.length ? `&${tag}: ${names.join(", ")}` : `No friends tagged &${tag}.`);
                } else {
                    const lines = Object.entries(tagsMap).map(([t, ids]) => `&${t} (${ids.length})`);
                    messages.sendBotMessage(ctx.channelId, lines.length ? `Friend tags: ${lines.join(", ")}` : "No friend tags configured.");
                }
                return { cancel: true };
            },
        },
    ],
});
