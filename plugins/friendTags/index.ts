const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "FriendTags_tags";
let tagsMap: Record<string, string[]> = {};

const settings = definePluginSettings({
    tagConfiguration: {
        type: OptionType.COMPONENT,
        description: "The tag configuration component",
        render(): Equicord.UiNode {
            const count = Object.keys(tagsMap).length;
            return {
                type: "text",
                text: count > 0
                    ? `${count} friend tag(s) configured. Use /friendtag add <tag> <userId> or /friendtag find <tag>.`
                    : "No friend tags yet. Use /friendtag add <tag> <userId> to organize friends.",
                color: "muted",
            };
        },
    },
});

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
            id: "vc-friend-tags",
            label: "Manage Friend Tags",
            onClick(event) {
                const userId = event.userId;
                if (!userId) {
                    const lines = Object.entries(tagsMap).map(([t, ids]) => `&${t} (${ids.length})`);
                    ui.modals.alert(
                        "FriendTags",
                        lines.length ? `Configured tags:\n${lines.join("\n")}` : "No friend tags configured yet. Use /friendtag add <tag> <userId>.",
                    );
                    return;
                }
                const user = stores.user(userId);
                const name = user?.global_name || user?.username || userId;
                const userTags = Object.entries(tagsMap)
                    .filter(([, ids]) => ids.includes(userId))
                    .map(([t]) => t);
                if (userTags.length > 0) {
                    ui.modals.confirm({
                        title: `Friend Tags — ${name}`,
                        body: `Current tags: ${userTags.map(t => `&${t}`).join(", ")}\n\nUse /friendtag add|remove <tag> ${userId} to edit specific tags.`,
                        confirmText: "Clear User Tags",
                        onConfirm() {
                            for (const t of userTags) {
                                tagsMap[t] = (tagsMap[t] ?? []).filter(id => id !== userId);
                                if (tagsMap[t].length === 0) delete tagsMap[t];
                            }
                            void dataStore.set(STORE_KEY, tagsMap);
                            native.showToast?.(`FriendTags: cleared tags for ${name}`, "info");
                        },
                    });
                    return;
                }
                const defaultTag = Object.keys(tagsMap)[0] || "favorites";
                native.copyToClipboard?.(`/friendtag add ${defaultTag} ${userId}`);
                ui.modals.confirm({
                    title: `Friend Tags — ${name}`,
                    body: `${name} has no tags yet.\nCopied "/friendtag add ${defaultTag} ${userId}" to clipboard.\n\nClick below to quick-tag with &${defaultTag}.`,
                    confirmText: `Tag &${defaultTag}`,
                    onConfirm() {
                        const list = tagsMap[defaultTag] ?? [];
                        if (!list.includes(userId)) list.push(userId);
                        tagsMap[defaultTag] = list;
                        void dataStore.set(STORE_KEY, tagsMap);
                        native.showToast?.(`FriendTags: tagged ${name} with &${defaultTag}`, "success");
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
                const tag = (ctx.args[1] || "").toLowerCase();
                const userId = ctx.args[2]?.replace(/\D/g, "") || "";
                if (sub === "add" && tag && userId) {
                    const list = tagsMap[tag] ?? [];
                    if (!list.includes(userId)) list.push(userId);
                    tagsMap[tag] = list;
                    void dataStore.set(STORE_KEY, tagsMap);
                    messages.sendBotMessage(ctx.channelId, `Tagged user ${userId} with &${tag}.`);
                } else if (sub === "remove" && tag && userId) {
                    tagsMap[tag] = (tagsMap[tag] ?? []).filter(id => id !== userId);
                    if (tagsMap[tag].length === 0) delete tagsMap[tag];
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
