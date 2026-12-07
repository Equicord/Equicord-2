const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

async function openStreamPreview(userId: string): Promise<void> {
    const user = userId ? stores.user(userId) : undefined;
    const displayName = user?.global_name || user?.username || userId || "User";
    const vs = userId ? stores.voiceState(userId) : undefined;

    if (!vs?.channel_id || !vs.self_stream) {
        native.showToast?.(`${displayName} is not currently streaming.`, "info");
        return;
    }

    const guildId = vs.guild_id || stores.channel(vs.channel_id)?.guild_id;
    const streamKey = guildId
        ? `guild:${guildId}:${vs.channel_id}:${userId}`
        : `call:${vs.channel_id}:${userId}`;

    try {
        const res = await RestAPI.get<{ url?: string; }>({
            url: `/streams/${encodeURIComponent(streamKey)}/preview`,
            query: { version: Date.now() },
        });
        const previewUrl = res.body?.url;
        if (previewUrl) {
            native.copyToClipboard?.(previewUrl);
            native.showToast?.(`Copied stream preview URL for ${displayName}.`, "success");
            ui.modals.confirm({
                title: `Stream Preview — ${displayName}`,
                body: `Streaming live in <#${vs.channel_id}>.\nPreview URL copied to clipboard:\n${previewUrl}`,
                confirmText: "Open in Browser",
                onConfirm() {
                    native.openExternal?.(previewUrl);
                },
            });
            return;
        }
    } catch {
        // Preview endpoint unavailable or user stream has no thumbnail yet
    }

    ui.modals.alert(
        `Stream Preview — ${displayName}`,
        `${displayName} is live streaming in <#${vs.channel_id}>.\nStream key: ${streamKey}\nNo preview thumbnail URL was returned.`,
    );
}

function handleContextClick(event: Equicord.UiClickEvent): void {
    const userId = event.userId;
    if (!userId) {
        native.showToast?.("Select a streaming user to view their preview.", "warning");
        return;
    }
    void openStreamPreview(userId);
}

definePlugin({
    name: "BiggerStreamPreview",
    description: "This plugin allows you to enlarge stream previews",
    tags: ["Media", "Appearance"],
    authors: [{ name: "phil", id: "305288513941667851" }],

    start() {
        cleanups.push(
            ui.contextMenus.add("user-context", {
                icon: "icons/ScreenStream.svg",
                id: "view-stream-preview",
                label: "View Stream Preview",
                onClick: handleContextClick,
            }),
            ui.contextMenus.add("stream-context", {
                icon: "icons/ScreenStream.svg",
                id: "view-stream-preview",
                label: "View Stream Preview",
                onClick: handleContextClick,
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "streampreview",
            description: "Check whether a user is currently streaming in a tracked voice channel",
            usage: "/streampreview <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const vs = userId ? stores.voiceState(userId) : undefined;
                if (!vs?.channel_id || !vs.self_stream) {
                    messages.sendBotMessage(ctx.channelId, `User ${userId || "?"} is not currently streaming.`);
                } else {
                    messages.sendBotMessage(ctx.channelId, `User ${userId} is live streaming in <#${vs.channel_id}>.`);
                    void openStreamPreview(userId);
                }
                return { cancel: true };
            },
        },
    ],
});
