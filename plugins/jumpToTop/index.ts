const { definePlugin, ui, stores, messages, native } = equicord;

let removeBtn: (() => void) | null = null;

definePlugin({
    name: "JumpToTop",
    description: "Adds a button to jump to the first message in a channel",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Kaerion", id: "1409130527973441658" }],

    start() {
        removeBtn = ui.headerBar.add("jump-to-top", {
            label: "Jump to Top",
            onClick(event) {
                const channelId = event.channelId;
                if (!channelId) {
                    native.showToast?.("JumpToTop: open a channel first or use /top", "info");
                    return;
                }
                const guildId = event.guildId || stores.channel(channelId)?.guild_id || "@me";
                const url = `https://discord.com/channels/${guildId}/${channelId}/0`;
                native.copyToClipboard?.(url);
                native.showToast?.(`JumpToTop: copied first message link (${url})`, "success");
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },

    commands: [
        {
            name: "top",
            description: "Copy the jump link to the very first message in this channel",
            execute(ctx) {
                const guildId = stores.channel(ctx.channelId)?.guild_id || "@me";
                const url = `https://discord.com/channels/${guildId}/${ctx.channelId}/0`;
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `First message link: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
