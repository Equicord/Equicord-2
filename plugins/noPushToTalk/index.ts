const { definePlugin } = equicord;

const USE_VAD = 1n << 25n;

function allowVadOnChannel(ch: Record<string, any>): boolean {
    if (!ch || !Array.isArray(ch.permission_overwrites)) return false;
    let changed = false;
    for (const ow of ch.permission_overwrites) {
        if (!ow) continue;
        try {
            const deny = BigInt(ow.deny ?? "0");
            if ((deny & USE_VAD) !== 0n) {
                ow.deny = (deny & ~USE_VAD).toString();
                changed = true;
            }
        } catch {
            // Ignore malformed bitfields.
        }
    }
    return changed;
}

function patchGuild(g: Record<string, any>): boolean {
    let changed = false;
    if (Array.isArray(g?.roles)) {
        for (const r of g.roles) {
            if (!r || r.permissions === undefined) continue;
            try {
                const perms = BigInt(r.permissions);
                if ((perms & USE_VAD) === 0n) {
                    r.permissions = (perms | USE_VAD).toString();
                    changed = true;
                }
            } catch {}
        }
    }
    if (Array.isArray(g?.channels)) {
        for (const ch of g.channels) {
            if (allowVadOnChannel(ch)) changed = true;
        }
    }
    return changed;
}

definePlugin({
    name: "NoPushToTalk",
    description: "Bypasses the push-to-talk requirement for voice activity in channels that enforce it.",
    authors: [{ name: "omaw", id: "1155026301791514655" }],
    tags: ["Servers", "Voice"],

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!Array.isArray(data?.guilds)) return;
            let changed = false;
            for (const g of data.guilds) {
                if (patchGuild(g)) changed = true;
            }
            if (changed) return data;
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (patchGuild(g)) return g;
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            if (allowVadOnChannel(ch)) return ch;
        },
        CHANNEL_UPDATE(ch: Record<string, any>) {
            if (allowVadOnChannel(ch)) return ch;
        },
    },
});
