const { definePlugin } = equicord;

let selfId: string | null = null;

function disableVideoInState(state: any): boolean {
    if (!state || typeof state !== "object") return false;
    if (selfId && state.user_id === selfId) return false;
    if (state.self_video === true) {
        state.self_video = false;
        return true;
    }
    return false;
}

definePlugin({
    name: "DisableCameras",
    description: "Disables cameras in a call by default",
    authors: [{ name: "Joona", id: "297410829589020673" }],
    tags: ["Appearance", "Customisation", "Media", "Privacy"],

    stop() {
        selfId = null;
    },

    gateway: {
        READY(data: { user?: { id?: string } }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
        },
    },

    gatewayBefore: {
        READY(data: any) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            let changed = false;
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.voice_states)) {
                        for (const vs of g.voice_states) {
                            if (disableVideoInState(vs)) changed = true;
                        }
                    }
                }
            }
            if (changed) return data;
        },
        GUILD_CREATE(data: any) {
            let changed = false;
            if (Array.isArray(data?.voice_states)) {
                for (const vs of data.voice_states) {
                    if (disableVideoInState(vs)) changed = true;
                }
            }
            if (changed) return data;
        },
        VOICE_STATE_UPDATE(data: any) {
            if (disableVideoInState(data)) return data;
        },
    },
});
