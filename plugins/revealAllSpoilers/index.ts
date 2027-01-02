import { addRevealShortcut } from "@api/MessageEvents";
import { Devs } from "@utils/constants";
import { log } from "@utils/Logger";
import definePlugin from "@utils/types";

let disposers: (() => void)[] = [];

definePlugin({
    name: "RevealAllSpoilers",
    description: "Ctrl-click a message to reveal its text spoilers. Hold Shift to include the other messages shown in that chat.",
    tags: ["Accessibility", "Chat", "Shortcuts", "Utility"],
    authors: [Devs.whqwert],
    isVencord: true,

    start() {
        // Phoenix reveals its own spoiler spans, so text, selection and code blocks stay native.
        try {
            disposers.push(addRevealShortcut({ id: "message", scope: "message", ctrlKey: true }));
            disposers.push(addRevealShortcut({ id: "chat", scope: "chat", ctrlKey: true, shiftKey: true }));
        } catch (e) {
            for (const dispose of disposers) dispose();
            disposers = [];
            log.warn(`RevealAllSpoilers: native spoiler shortcuts are unavailable: ${e instanceof Error ? e.message : e}`);
        }
    },

    stop() {
        for (const dispose of disposers) dispose();
        disposers = [];
    },
});
