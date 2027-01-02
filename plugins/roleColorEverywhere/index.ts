import { refreshMessageAccessories } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { addNativeMentionRules } from "@utils/mentionAccessory";
import definePlugin, { OptionType } from "@utils/types";

let stopMentions: (() => void) | undefined;

function startMentions() {
    stopMentions = addNativeMentionRules("RoleColorEverywhere", () => settings.store.chatMentions);
    refreshMessageAccessories();
}

const settings = definePluginSettings({
    chatMentions: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in chat mentions (including in the message box)",
        onChange() {
            if (!stopMentions) return;
            stopMentions();
            startMentions();
        },
    },
    memberList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in member list role headers",
        restartNeeded: true,
    },
    voiceUsers: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the voice chat user list",
        restartNeeded: true,
    },
    reactorsList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the reactors list",
        restartNeeded: true,
    },
    pollResults: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the poll results",
        restartNeeded: true,
    },
    colorChatMessages: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Color chat messages based on the author's role color",
        restartNeeded: true,
    },
    messageSaturation: {
        type: OptionType.SLIDER,
        description: "Intensity of message coloring.",
        markers: [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100],
        default: 30,
    },
});

definePlugin({
    name: "RoleColorEverywhere",
    description: "Adds the top role color anywhere possible",
    tags: ["Roles", "Appearance"],
    authors: [Devs.KingFish, Devs.lewisakura, Devs.AutumnVN, Devs.Kyuuhachi, Devs.jamesbt365],
    isVencord: true,
    settings,

    start() {
        startMentions();
    },

    stop() {
        stopMentions?.();
        stopMentions = undefined;
    },
});
