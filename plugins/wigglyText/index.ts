import { definePluginSettings } from "@api/Settings";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { copyToClipboard } from "@utils/clipboard";
import { EquicordDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import definePlugin, { OptionType } from "@utils/types";

const STYLE_ID = "wiggly-text-keyframes";
let running = false;
let stopSyntax: (() => void) | undefined;

// Phoenix has no animated text node, so each marker pair renders as the chosen native styled span.
const delimiters = [["<~", "~>"], ["^~", "~^"], [")~", "~("]] as const;

const dirMap = {
    x: "0.6s wiggle-wavy-x alternate ease-in-out infinite",
    y: "1.2s wiggle-wavy-y linear infinite",
};

const examples = ["<~left and right~>", "^~up and down~^", ")~in a circle~("];

const settings = definePluginSettings({
    examples: {
        type: OptionType.COMPONENT,
        description: "Examples",
        render: () => ({
            type: "stack", gap: 6,
            children: examples.map((label, i): Equicord.UiNode => ({
                type: "button", id: `wiggle-${i}`, label, action: label, icon: "icons/Copy.svg", tooltip: "Copy",
            })),
        }),
        onAction(action) {
            if (examples.includes(action)) copyToClipboard?.(action);
        },
    },
    style: {
        type: OptionType.SELECT,
        description: "Native text style for wiggly text",
        options: [
            { label: "Italic", value: "italic", default: true },
            { label: "Bold", value: "bold" },
            { label: "Underline", value: "underline" },
        ],
        onChange() {
            if (running) startSyntax();
        },
    },
    intensity: {
        type: OptionType.SLIDER,
        description: "Animation intensity in px",
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        default: 4,
        onChange() {
            if (running) updateStyles();
        },
    },
});

function updateStyles(): void {
    const inten = `${Number(settings.store.intensity) || 4}px`;
    registerStyle(
        STYLE_ID,
        `
.wiggle-inner {
    position: relative;
    top: 0;
    left: 0;
}
.wiggle-inner.wiggle-inner-x {
    animation: ${dirMap.x};
}
.wiggle-inner.wiggle-inner-y {
    animation: ${dirMap.y};
}
.wiggle-inner.wiggle-inner-xy {
    animation: ${dirMap.x}, ${dirMap.y};
}
@keyframes wiggle-wavy-x {
    from { left: -${inten}; }
    to { left: ${inten}; }
}
@keyframes wiggle-wavy-y {
    0% { top: 0; animation-timing-function: ease-out; }
    25% { top: -${inten}; animation-timing-function: ease-in; }
    50% { top: 0; animation-timing-function: ease-out; }
    75% { top: ${inten}; animation-timing-function: ease-in; }
}`.trim(),
    );
}

function startSyntax(): void {
    stopSyntax?.();
    const style = settings.store.style ?? "italic";
    const disposers: (() => void)[] = [];
    stopSyntax = () => disposers.splice(0).forEach(dispose => dispose());
    try {
        delimiters.forEach(([open, close], i) =>
            disposers.push(equicord.ui.markdown.addSyntax({ id: `wiggle-${i}`, open, close, style })));
    } catch (e) {
        stopSyntax();
        stopSyntax = undefined;
        log.warn(`WigglyText: native Markdown syntax is unavailable: ${e instanceof Error ? e.message : e}`);
    }
}

definePlugin({
    name: "WigglyText",
    description: "Adds wiggly text markers, parsed natively and shown in a native text style.",
    tags: ["Appearance", "Customisation", "Fun"],
    authors: [EquicordDevs.nexpid],
    settings,

    start() {
        running = true;
        updateStyles();
        startSyntax();
    },

    stop() {
        running = false;
        stopSyntax?.();
        stopSyntax = undefined;
        unregisterStyle(STYLE_ID);
    },
});
