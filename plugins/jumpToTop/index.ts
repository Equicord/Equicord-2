const { definePlugin, ui, stores, RestAPI, native } = equicord;

let removeBtn: (() => void) | undefined;

async function jumpToTop(channelId?: string, guildId?: string) {
    if (!channelId) throw new Error("Open a channel before jumping to its first message.");
    if (!native.openExternal) throw new Error("Opening Discord links is unavailable on this build.");
    const ch = stores.channel(channelId);
    if (ch && (Number(ch.type) === 15 || Number(ch.type) === 16)) {
        throw new Error("Jump to Top is not available on forum index channels.");
    }
    const { body } = await RestAPI.get<{ id: string; }[]>({
        url: `/channels/${channelId}/messages`,
        query: { after: "0", limit: 1 },
    });
    const first = Array.isArray(body) ? body[0]?.id : undefined;
    if (!first) throw new Error("This channel has no messages.");
    const guild = guildId || ch?.guild_id || "@me";
    native.openExternal(`discord://-/channels/${guild}/${channelId}/${first}`);
}

function showError(error: unknown) {
    native.showToast?.(error instanceof Error ? error.message : String(error), "warning");
}

definePlugin({
    name: "JumpToTop",
    description: "Adds a button to jump to the first message in a channel",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Kaerion", id: "1409130527973441658" }],

    start() {
        removeBtn = ui.headerBar.add("jump-to-top", {
            icon: "icons/ChevronLargeUp.svg",
            tooltip: "Jump to Top",
            onClick: ({ channelId, guildId }) => jumpToTop(channelId, guildId).catch(showError),
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = undefined;
    },

    commands: [{
        name: "top",
        description: "Jump to the first message in this channel",
        execute(ctx) {
            void jumpToTop(ctx.channelId).catch(showError);
            return { cancel: true };
        },
    }],
});
