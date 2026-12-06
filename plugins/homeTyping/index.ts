const { definePlugin, ui, stores } = equicord;

let removeSlot: (() => void) | null = null;
const dmTypers = new Map<string, number>();

definePlugin({
    name: "HomeTyping",
    description: "Changes the home button to a typing indicator if someone in your dms is typing",
    tags: ["Chat"],
    authors: [{ name: "Samwich", id: "976176454511509554" }],

    start() {
        removeSlot = ui.serverList.add("home-typing", { label: "DM Typing Indicator" });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
        dmTypers.clear();
    },

    gateway: {
        TYPING_START(data: Record<string, any>) {
            const cid = data?.channel_id ? String(data.channel_id) : "";
            const uid = data?.user_id ? String(data.user_id) : "";
            if (!cid || !uid || data.guild_id) return;
            const ch = stores.channel(cid);
            if (ch?.guild_id) return;
            dmTypers.set(uid, Date.now() + 10_000);
        },
    },
});
