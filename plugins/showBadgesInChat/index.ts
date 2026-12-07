const { OptionType, definePlugin, definePluginSettings, badges, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    showEquicordDonor: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Equicord Donor badges in chat.",
        hidden: true,
        default: true,
    },
    EquicordDonorPosition: {
        type: OptionType.NUMBER,
        description: "The position of the Equicord Donor badges.",
        hidden: true,
        default: 0,
    },
    showEquicordContributor: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Equicord Contributor badges in chat.",
        hidden: true,
        default: true,
    },
    EquicordContributorPosition: {
        type: OptionType.NUMBER,
        description: "The position of the Equicord Contributor badge.",
        hidden: true,
        default: 1,
    },
    showVencordDonor: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Vencord donor badges in chat.",
        hidden: true,
        default: true,
    },
    VencordDonorPosition: {
        type: OptionType.NUMBER,
        description: "The position of the Vencord Donor badges.",
        hidden: true,
        default: 4,
    },
    showVencordContributor: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Vencord contributor badges in chat.",
        hidden: true,
        default: true,
    },
    VencordContributorPosition: {
        type: OptionType.NUMBER,
        description: "The position of the Vencord Contributor badge.",
        hidden: true,
        default: 5,
    },
    showDiscordProfile: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Discord profile badges in chat.",
        hidden: true,
        default: true,
    },
    DiscordProfilePosition: {
        type: OptionType.NUMBER,
        description: "The position of the Discord profile badges.",
        hidden: true,
        default: 6,
    },
    showDiscordNitro: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Discord Nitro badges in chat.",
        hidden: true,
        default: true,
    },
    DiscordNitroPosition: {
        type: OptionType.NUMBER,
        description: "The position of the Discord Nitro badge.",
        hidden: true,
        default: 7,
    },
    badgeSettings: {
        type: OptionType.COMPONENT,
        description: "Setup badge layout and visibility",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "switch", id: "eq-donor", label: "Show Equicord Donor badges", value: Boolean(settings.store.showEquicordDonor), action: "toggle-eq-donor" },
                    { type: "switch", id: "eq-contrib", label: "Show Equicord Contributor badges", value: Boolean(settings.store.showEquicordContributor), action: "toggle-eq-contrib" },
                    { type: "switch", id: "vc-donor", label: "Show Vencord Donor badges", value: Boolean(settings.store.showVencordDonor), action: "toggle-vc-donor" },
                    { type: "switch", id: "discord-prof", label: "Show Discord Profile badges", value: Boolean(settings.store.showDiscordProfile), action: "toggle-discord" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "toggle-eq-donor") settings.store.showEquicordDonor = !settings.store.showEquicordDonor;
            else if (action === "toggle-eq-contrib") settings.store.showEquicordContributor = !settings.store.showEquicordContributor;
            else if (action === "toggle-vc-donor") settings.store.showVencordDonor = !settings.store.showVencordDonor;
            else if (action === "toggle-discord") settings.store.showDiscordProfile = !settings.store.showDiscordProfile;
        },
    },
});

const PUBLIC_FLAG_LABELS: ReadonlyArray<readonly [number, string]> = [
    [1 << 0, "Discord Staff"],
    [1 << 1, "Partnered Server Owner"],
    [1 << 2, "HypeSquad Events"],
    [1 << 3, "Bug Hunter Level 1"],
    [1 << 6, "HypeSquad Bravery"],
    [1 << 7, "HypeSquad Brilliance"],
    [1 << 8, "HypeSquad Balance"],
    [1 << 9, "Early Supporter"],
    [1 << 14, "Bug Hunter Level 2"],
    [1 << 17, "Early Verified Bot Developer"],
    [1 << 18, "Moderator Programs Alumni"],
    [1 << 22, "Active Developer"],
];

function collectUserBadges(userId: string): string[] {
    const out: string[] = [];
    for (const b of badges.get(userId)) {
        out.push(b.description || b.id);
    }
    const user = stores.user(userId);
    if (user) {
        if (settings.store.showDiscordProfile) {
            const flags = Number(user.public_flags ?? user.flags ?? 0);
            for (const [bit, label] of PUBLIC_FLAG_LABELS) {
                if ((flags & bit) !== 0) out.push(label);
            }
        }
        if (settings.store.showDiscordNitro && Number(user.premium_type ?? 0) > 0) {
            out.push("Discord Nitro");
        }
    }
    return out;
}

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "ShowBadgesInChat",
    description: "Shows the message author's badges beside their name in chat.",
    tags: ["Appearance", "Chat"],
    authors: [
        { name: "Inbestigator", id: "761777382041714690" },
        { name: "krystalskullofficial", id: "929208515883569182" },
    ],
    settings,

    start() {
        removeDeco = ui.messageDecorations.add("show-badges-in-chat", {
            label: "Chat Badges",
            onClick(event) {
                const msg = event.channelId && event.messageId
                    ? stores.message(event.channelId, event.messageId)
                    : undefined;
                const userId = event.userId || msg?.author?.id || stores.me()?.id || "";
                if (!userId) {
                    native.showToast?.("ShowBadgesInChat: no user found for this message.", "warning");
                    return;
                }
                const user = stores.user(userId);
                const displayName = user?.global_name || user?.username || msg?.author?.username || userId;
                const list = collectUserBadges(userId);
                if (!list.length) {
                    native.showToast?.(`No badges found for ${displayName}.`, "info");
                    return;
                }
                ui.modals.alert(
                    `Badges — ${displayName}`,
                    list.map(b => `• ${b}`).join("\n"),
                );
            },
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },

    commands: [
        {
            name: "chatbadges",
            description: "List all Equicord/Vencord/plugin badges registered for a user",
            usage: "/chatbadges [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /chatbadges <userId>");
                    return { cancel: true };
                }
                const list = badges.get(userId);
                const desc = list.map(b => b.description || b.id);
                messages.sendBotMessage(
                    ctx.channelId,
                    desc.length ? `Badges for ${userId}: ${desc.join(", ")}` : `No badges registered for ${userId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
