const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

let removeMenu: (() => void) | null = null;

async function duplicateCategory(categoryId: string, notifyChannelId: string): Promise<void> {
    const cat = stores.channel(categoryId);
    if (!cat || !cat.guild_id) {
        messages.sendBotMessage(notifyChannelId, `DuplicateCategory: category ${categoryId} not found in stores.`);
        return;
    }
    const guildId = String(cat.guild_id);
    const created = await RestAPI.post({
        url: `/guilds/${guildId}/channels`,
        body: {
            name: `${cat.name || "Category"} (Copy)`,
            type: 4,
            permission_overwrites: Array.isArray(cat.permission_overwrites) ? cat.permission_overwrites : [],
        },
    });
    const newParentId = created.body?.id;
    const children = stores.channels(guildId).filter(c => c?.parent_id === categoryId);
    for (const child of children) {
        await RestAPI.post({
            url: `/guilds/${guildId}/channels`,
            body: {
                name: child.name,
                type: child.type,
                parent_id: newParentId ?? null,
                topic: child.topic ?? undefined,
                nsfw: Boolean(child.nsfw),
                permission_overwrites: Array.isArray(child.permission_overwrites) ? child.permission_overwrites : [],
            },
        });
    }
    messages.sendBotMessage(notifyChannelId, `Duplicated category "${cat.name}" with ${children.length} child channel(s).`);
}

definePlugin({
    name: "DuplicateCategory",
    description: "Adds an option to duplicate a category with the same permissions.",
    tags: ["Utility"],
    authors: [{ name: "lethied", id: "892246841016590386" }],

    start() {
        removeMenu = ui.contextMenus.add("channel-context", {
            id: "vc-duplicate-category",
            label: "Duplicate Category",
            onClick(event) {
                const targetChannelId = event.channelId || "";
                const ch = targetChannelId ? stores.channel(targetChannelId) : undefined;
                const categoryId = Number(ch?.type) === 4
                    ? targetChannelId
                    : (ch?.parent_id ? String(ch.parent_id) : "");
                const cat = categoryId ? stores.channel(categoryId) : undefined;
                if (!cat || !cat.guild_id) {
                    native.showToast?.("Select a category or a channel inside a category to duplicate.", "warning");
                    return;
                }
                const guildId = String(cat.guild_id);
                const childCount = stores.channels(guildId).filter(c => c?.parent_id === categoryId).length;
                ui.modals.confirm({
                    title: "Duplicate Category",
                    body: `Duplicate category "${cat.name || categoryId}" and its ${childCount} child channel(s) with permissions?`,
                    confirmText: "Duplicate",
                    onConfirm() {
                        void duplicateCategory(categoryId, targetChannelId)
                            .then(() => {
                                native.showToast?.(`Duplicated category "${cat.name || categoryId}" (${childCount} child channels).`, "success");
                            })
                            .catch(() => {
                                native.showToast?.(`Failed to duplicate category "${cat.name || categoryId}".`, "danger");
                            });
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
            name: "dupcategory",
            description: "Duplicate a server category and its child channels with permissions",
            usage: "/dupcategory <categoryId>",
            execute(ctx) {
                const catId = (ctx.args[0] || "").trim();
                if (!catId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /dupcategory <categoryId>");
                    return { cancel: true };
                }
                void duplicateCategory(catId, ctx.channelId).catch(() => {
                    messages.sendBotMessage(ctx.channelId, `DuplicateCategory: failed to duplicate category ${catId}.`);
                });
                return { cancel: true };
            },
        },
    ],
});
