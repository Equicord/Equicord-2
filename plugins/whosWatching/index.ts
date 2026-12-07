const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    showPanel: {
        description: "Show spectators under screenshare panel",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

const streamViewers = new Map<string, string[]>();
let removeSlot: (() => void) | null = null;

function formatStreamViewers(): { lines: string[]; totalViewers: number; } {
    const lines: string[] = [];
    let totalViewers = 0;
    for (const [key, ids] of streamViewers.entries()) {
        totalViewers += ids.length;
        const names = ids.map(id => stores.user(id)?.global_name || stores.user(id)?.username || id);
        lines.push(`${key}: ${names.length ? names.join(", ") : "0 spectators"}`);
    }
    return { lines, totalViewers };
}

definePlugin({
    name: "WhosWatching",
    description: "Hover over the screenshare icon to view what users are watching your stream",
    tags: ["Activity"],
    authors: [
        { name: "fres", id: "843448897737064448" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    start() {
        if (settings.store.showPanel) {
            removeSlot = ui.userArea.add("whos-watching", {
                icon: "icons/Eye.svg",
                label: "Stream Spectators",
                onClick() {
                    if (streamViewers.size === 0) {
                        native.showToast?.("WhosWatching: no active tracked streams right now.", "info");
                        return;
                    }
                    const { lines, totalViewers } = formatStreamViewers();
                    ui.modals.confirm({
                        title: `Stream Spectators (${totalViewers})`,
                        body: lines.join("\n"),
                        confirmText: "Copy Spectator List",
                        onConfirm() {
                            native.copyToClipboard?.(lines.join("\n"));
                            native.showToast?.(`WhosWatching: copied ${totalViewers} spectator(s) to clipboard.`, "success");
                        },
                    });
                },
            });
        }
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
        streamViewers.clear();
    },

    gateway: {
        STREAM_CREATE(data: Record<string, any>) {
            if (typeof data?.stream_key === "string") {
                streamViewers.set(data.stream_key, Array.isArray(data.viewer_ids) ? data.viewer_ids.map(String) : []);
            }
        },
        STREAM_UPDATE(data: Record<string, any>) {
            if (typeof data?.stream_key === "string" && Array.isArray(data.viewer_ids)) {
                streamViewers.set(data.stream_key, data.viewer_ids.map(String));
            }
        },
        STREAM_DELETE(data: Record<string, any>) {
            if (typeof data?.stream_key === "string") {
                streamViewers.delete(data.stream_key);
            }
        },
    },

    commands: [
        {
            name: "viewers",
            description: "List users currently watching tracked streams",
            execute(ctx) {
                if (streamViewers.size === 0) {
                    messages.sendBotMessage(ctx.channelId, "WhosWatching: no active tracked streams.");
                    return { cancel: true };
                }
                const lines: string[] = [];
                for (const [key, ids] of streamViewers.entries()) {
                    const names = ids.map(id => stores.user(id)?.global_name || stores.user(id)?.username || id);
                    lines.push(`${key}: ${names.length ? names.join(", ") : "0 spectators"}`);
                }
                messages.sendBotMessage(ctx.channelId, lines.join("\n"));
                return { cancel: true };
            },
        },
    ],
});
