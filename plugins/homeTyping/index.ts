const { definePlugin, ui, stores, native } = equicord;

let removeSlot: (() => void) | null = null;
const dmTypers = new Map<string, { channelId: string; expiresAt: number; }>();

definePlugin({
    name: "HomeTyping",
    description: "Changes the home button to a typing indicator if someone in your dms is typing",
    tags: ["Chat"],
    authors: [{ name: "Samwich", id: "976176454511509554" }],

    start() {
        removeSlot = ui.serverList.add("home-typing", {
            label: "DM Typing Indicator",
            onClick() {
                const now = Date.now();
                const active: { userId: string; channelId: string; }[] = [];
                for (const [uid, info] of dmTypers.entries()) {
                    if (info.expiresAt <= now) {
                        dmTypers.delete(uid);
                    } else {
                        active.push({ userId: uid, channelId: info.channelId });
                    }
                }
                if (!active.length) {
                    native.showToast?.("HomeTyping: nobody is currently typing in your DMs", "info");
                    return;
                }
                const firstUrl = `https://discord.com/channels/@me/${active[0].channelId}`;
                native.copyToClipboard?.(firstUrl);
                const lines = active.map(({ userId, channelId }) => {
                    const u = stores.user(userId);
                    const name = u?.global_name || u?.username || userId;
                    return `• ${name} — https://discord.com/channels/@me/${channelId}`;
                });
                ui.modals.alert(
                    `HomeTyping — ${active.length} Active DM Typer(s)`,
                    `${lines.join("\n")}\n\nCopied link to ${firstUrl}.`,
                );
            },
        });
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
            dmTypers.set(uid, { channelId: cid, expiresAt: Date.now() + 10_000 });
        },
    },
});
