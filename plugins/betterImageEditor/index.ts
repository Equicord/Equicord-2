const { OptionType, definePlugin, definePluginSettings, storage, native } = equicord;

const LIB_KEY = "library";
const CROPS_KEY = "crops";

const settings = definePluginSettings({
    librarySize: {
        type: OptionType.SLIDER,
        description: "How many pictures to keep on each shelf.",
        markers: [6, 12, 24, 48, 100],
        default: 24,
    },
    rememberCrop: {
        type: OptionType.BOOLEAN,
        description: "Restore the zoom and position you last used for a picture.",
        default: true,
    },
    forgetFraming: {
        type: OptionType.COMPONENT,
        description: "Drop every remembered crop and open each picture the way Discord would.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "bie-forget",
                label: "Forget remembered framing",
                action: "forget-framing",
            };
        },
        onAction(action: string) {
            if (action === "forget-framing") {
                storage.set(CROPS_KEY, {});
                native.showToast?.("Forgot remembered image crops.");
            }
        },
    },
    saveCropped: {
        type: OptionType.BOOLEAN,
        description: "Keep a copy of each picture after you crop it.",
        default: true,
    },
    askBeforeSavingCropped: {
        type: OptionType.BOOLEAN,
        description: "Ask first, instead of keeping the cropped copy automatically.",
        default: false,
    },
    transfer: {
        type: OptionType.COMPONENT,
        description: "Carry your pictures, and how each one is framed, to another device.",
        render(): Equicord.UiNode {
            return {
                type: "row",
                children: [
                    { type: "button", id: "bie-export", label: "Export to clipboard", action: "export" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "export") {
                const payload = JSON.stringify({
                    library: storage.get(LIB_KEY, []),
                    crops: storage.get(CROPS_KEY, {}),
                });
                native.copyToClipboard?.(payload);
                native.showToast?.("Copied BetterImageEditor library JSON to clipboard.");
            }
        },
    },
    clearLibrary: {
        type: OptionType.COMPONENT,
        description: "Throw away every picture you have saved.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "bie-clear",
                label: "Clear saved pictures",
                variant: "danger",
                action: "clear-library",
            };
        },
        onAction(action: string) {
            if (action === "clear-library") {
                storage.set(LIB_KEY, []);
                storage.set(CROPS_KEY, {});
                native.showToast?.("Cleared BetterImageEditor saved pictures.");
            }
        },
    },
});

definePlugin({
    name: "BetterImageEditor",
    description: "Keeps a shelf of your pictures in the avatar and banner editor, and remembers how you cropped each one.",
    authors: [{ name: "heart_menace", id: "281162701303185408" }],
    settings,
});
