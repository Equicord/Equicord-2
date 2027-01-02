import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { addNativeMentionRules } from "@utils/mentionAccessory";
import definePlugin, { OptionType } from "@utils/types";

let stopMentions: (() => void) | undefined;

const settings = definePluginSettings({
    showAtSymbol: {
        displayName: "Show @ Symbol",
        type: OptionType.BOOLEAN,
        description: "Show the @ symbol on user mentions.",
        default: true,
        // Phoenix owns the native mention label, which always keeps its @.
        hidden: true,
    },
});

definePlugin({
    name: "MentionAvatars",
    description: "Shows avatars and role icons for mentions.",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.Ven, Devs.SerStars],
    isVencord: true,
    settings,

    start() {
        stopMentions = addNativeMentionRules("MentionAvatars");
    },

    stop() {
        stopMentions?.();
        stopMentions = undefined;
    },
});
