const { definePlugin, ui, stores, messages, native } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "CopyUserURLs",
    description: "Adds a 'Copy User URL' option to the user context menu.",
    tags: ["Utility", "Friends"],
    authors: [{ name: "castdrian", id: "224617799434108928" }],

    start() {
        removeMenu = ui.contextMenus.add("user-context", {
            id: "vc-copy-user-url",
            label: "Copy User URL",
            onClick: () => {
                const id = stores.me()?.id;
                if (!id) {
                    native.showToast?.("CopyUserURLs: use /copyuserurl <userId>", 0);
                    return;
                }
                const url = `<https://discord.com/users/${id}>`;
                native.copyToClipboard?.(url);
                native.showToast?.(`Copied ${url}`, 1);
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "copyuserurl",
            description: "Copy a user's Discord profile URL (<https://discord.com/users/ID>)",
            usage: "/copyuserurl [userId]",
            execute(ctx) {
                const id = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!id) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /copyuserurl <userId>");
                    return { cancel: true };
                }
                const url = `<https://discord.com/users/${id}>`;
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Copied user URL: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
