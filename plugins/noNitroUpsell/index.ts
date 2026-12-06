const { definePlugin } = equicord;

let selfId: string | null = null;

definePlugin({
    name: "NoNitroUpsell",
    description: "Removes all of Discord's nitro upsells by tricking the client into thinking you have nitro.",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    tags: ["Utility"],

    stop() {
        selfId = null;
    },

    gatewayBefore: {
        READY(data: any) {
            if (!data?.user || typeof data.user !== "object") return;
            if (typeof data.user.id === "string") selfId = data.user.id;
            if (data.user.premium_type !== 2) {
                data.user.premium_type = 2;
                return data;
            }
        },
        USER_UPDATE(data: any) {
            if (!data || typeof data !== "object") return;
            if (selfId && data.id && data.id !== selfId) return;
            if (data.premium_type !== 2) {
                data.premium_type = 2;
                return data;
            }
        },
    },
});
