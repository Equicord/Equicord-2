import { UserStore } from "@api/Stores";
import { addStreamChangeListener, parseStreamKey } from "@api/Voice";
import { Devs } from "@utils/constants";
import { setStreamerMode } from "@utils/native";
import definePlugin from "@utils/types";

let removeListener: (() => void) | undefined;

function toggleStreamerMode(change: Equicord.StreamChange) {
    const me = UserStore.getCurrentUser()?.id;
    if (!me || change.type === "update" || parseStreamKey(change.streamKey)?.ownerId !== me) return;

    setStreamerMode?.(change.type === "create");
}

definePlugin({
    name: "StreamerModeOn",
    description: "Automatically enables streamer mode when you start streaming in Discord",
    authors: [Devs.IcedMarina],
    isVencord: true,
    tags: ["Privacy", "Utility"],
    start() {
        removeListener = addStreamChangeListener(toggleStreamerMode);
    },
    stop() {
        removeListener?.();
        removeListener = undefined;
    },
});
