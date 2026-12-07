const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

let removeMenu: (() => void) | null = null;

async function duplicateCategory(category: Record<string, any>, copyPermissions: boolean, name: string): Promise<void> {
    await RestAPI.post({
        url: `/guilds/${category.guild_id}/channels`,
        body: {
            name,
            type: 4,
            permission_overwrites: copyPermissions && Array.isArray(category.permission_overwrites)
                ? category.permission_overwrites
                : [],
        },
    });
}

function getCategory(id?: string): Record<string, any> | undefined {
    const channel = id && stores.channel(id);
    return channel && Number(channel.type) === 4 && channel.guild_id ? channel : undefined;
}

definePlugin({
    name: "DuplicateCategory",
    description: "Adds an option to duplicate a category with the same permissions.",
    tags: ["Utility"],
    authors: [{ name: "lethied", id: "892246841016590386" }],

    start() {
        removeMenu = ui.contextMenus.add("channel-context", {
            icon: "icons/Copy.svg",
            id: "vc-duplicate-category",
            label: "Duplicate Category",
            onClick(event) {
                const category = getCategory(event.channelId);
                if (!category) {
                    native.showToast?.("Right-click a server category to duplicate it.", "warning");
                    return;
                }
                const name = String(category.name);
                ui.modals.confirm({
                    title: "Duplicate Category",
                    body: `Create another category named “${name}” with the same permission overwrites?`,
                    confirmText: "Create Category",
                    onConfirm() {
                        void duplicateCategory(category, true, name)
                            .then(() => native.showToast?.("Category created.", "success"))
                            .catch(() => native.showToast?.("Could not create the category. Check your permissions.", "danger"));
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
            description: "Duplicate a category with optional permission overwrites and a custom name",
            usage: "/dupcategory <categoryId> [--without-permissions] [name]",
            execute(ctx) {
                const [id, ...args] = ctx.args;
                const category = getCategory(id?.replace(/[<#>]/g, ""));
                if (!category) return { reply: "Usage: /dupcategory <categoryId> [--without-permissions] [name]" };
                const copyPermissions = args[0] !== "--without-permissions";
                const name = args.slice(copyPermissions ? 0 : 1).join(" ").trim() || String(category.name);
                if (name.length > 100) return { reply: "A category name can contain up to 100 characters." };
                void duplicateCategory(category, copyPermissions, name)
                    .then(() => messages.sendBotMessage(ctx.channelId, "Category created."))
                    .catch(() => messages.sendBotMessage(ctx.channelId, "Could not create the category. Check your permissions."));
                return { cancel: true };
            },
        },
    ],
});
