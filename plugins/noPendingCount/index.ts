const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    hideFriendRequestsCount: {
        type: OptionType.BOOLEAN,
        description: "Hide incoming friend requests count",
        default: true,
        restartNeeded: true,
    },
    hideMessageRequestsCount: {
        type: OptionType.BOOLEAN,
        description: "Hide message requests count",
        default: true,
        restartNeeded: true,
    },
    hidePremiumOffersCount: {
        type: OptionType.BOOLEAN,
        description: "Hide nitro offers count",
        default: true,
        restartNeeded: true,
    },
});

definePlugin({
    name: "NoPendingCount",
    description: "Removes the ping count of incoming friend requests, message requests, and nitro offers.",
    authors: [{ name: "amia", id: "142007603549962240" }],
    tags: ["Notifications", "Appearance"],
    settings,

    gatewayBefore: {
        READY(data: Record<string, any>) {
            let changed = false;
            if (settings.store.hideFriendRequestsCount && Array.isArray(data?.relationships)) {
                const before = data.relationships.length;
                data.relationships = data.relationships.filter((r: any) => r?.type !== 3);
                if (data.relationships.length !== before) changed = true;
            }
            if (settings.store.hideMessageRequestsCount && Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) {
                    if (ch?.is_message_request && !ch.is_spam) {
                        ch.is_message_request = false;
                        changed = true;
                    }
                }
            }
            if (changed) return data;
        },
        RELATIONSHIP_ADD(r: { type?: number }) {
            if (settings.store.hideFriendRequestsCount && r?.type === 3) return false;
        },
    },
});
