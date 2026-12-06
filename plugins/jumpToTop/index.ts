const { definePlugin, ui, stores, messages, native } = equicord;

let removeBtn: (() => void) | null = null;

definePlugin({
    name: "JumpToTop",
    description: "Adds a button to jump to the first message in a channel",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Kaerion", id: "1409130527973441658" }],

    start() {
        removeBtn = ui.headerBar.add("jump-to-top", { label: "Jump to Top" });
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
