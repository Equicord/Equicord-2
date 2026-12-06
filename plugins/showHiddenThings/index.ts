const { OptionType, definePlugin, definePluginSettings } = equicord;

const MODERATE_MEMBERS = 1n << 40n;
const MANAGE_GUILD = 1n << 5n;

const settings = definePluginSettings({
    showTimeouts: {
        type: OptionType.BOOLEAN,
        description: "Show member timeout icons in chat.",
        default: true,
        restartNeeded: true,
    },
    showInvitesPaused: {
        type: OptionType.BOOLEAN,
        description: "Show the invites paused tooltip in the server list.",
        default: true,
        restartNeeded: true,
    },
    showModView: {
        type: OptionType.BOOLEAN,
        description: "Show the member mod view context menu item in all servers.",
        default: true,
        restartNeeded: true,
    },
});

function grantReadOnlyModBits(g: Record<string, any>): boolean {
    if (!Array.isArray(g?.roles)) return false;
    let extra = 0n;
    if (settings.store.showTimeouts || settings.store.showModView) extra |= MODERATE_MEMBERS;
    if (settings.store.showInvitesPaused) extra |= MANAGE_GUILD;
    if (extra === 0n) return false;
    let changed = false;
    for (const r of g.roles) {
        if (!r || r.permissions === undefined) continue;
        try {
            const p = BigInt(r.permissions);
            if ((p & extra) !== extra) {
                r.permissions = (p | extra).toString();
                changed = true;
            }
        } catch {}
    }
    return changed;
}

definePlugin({
    name: "ShowHiddenThings",
    description: "Displays various hidden & moderator-only things regardless of permissions.",
    authors: [{ name: "Dolfies", id: "852892297661906993" }],
    tags: ["Servers", "Utility"],
    settings,

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!Array.isArray(data?.guilds)) return;
            let changed = false;
            for (const g of data.guilds) {
                if (grantReadOnlyModBits(g)) changed = true;
            }
            if (changed) return data;
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (grantReadOnlyModBits(g)) return g;
        },
    },
});
