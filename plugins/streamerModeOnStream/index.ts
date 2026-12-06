const { definePlugin, native } = equicord;

let selfId: string | null = null;
let streaming = false;

function isOwnStream(streamKey: unknown): boolean {
    if (typeof streamKey !== "string" || !selfId) return false;
    const parts = streamKey.split(":");
    return parts[parts.length - 1] === selfId;
}

function setStreaming(active: boolean): void {
    if (streaming === active) return;
    streaming = active;
    native.showToast?.(active ? "Streamer Mode enabled (streaming)" : "Streamer Mode disabled");
}

definePlugin({
    name: "StreamerModeOn",
    description: "Automatically enables streamer mode when you start streaming in Discord",
    authors: [{ name: "icedmarina", id: "594406131670188042" }],
    tags: ["Privacy", "Utility"],

    stop() {
        selfId = null;
        streaming = false;
    },

    gateway: {
        READY(data: { user?: { id?: string } }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
        },
        STREAM_CREATE(data: { stream_key?: string }) {
            if (isOwnStream(data?.stream_key)) setStreaming(true);
        },
        STREAM_DELETE(data: { stream_key?: string }) {
            if (isOwnStream(data?.stream_key)) setStreaming(false);
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; self_stream?: boolean; channel_id?: string | null }) {
            if (!selfId || vs?.user_id !== selfId) return;
            setStreaming(Boolean(vs.channel_id && vs.self_stream));
        },
    },
});
