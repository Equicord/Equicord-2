const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const RenderType = {
    FOREGROUND: 0,
    BLOCK: 1,
    BACKGROUND: 2,
} as const;

const BlockDisplayType = {
    RIGHT: 0,
    LEFT: 1,
    BOTH: 2,
} as const;

const settings = definePluginSettings({
    renderType: {
        type: OptionType.SELECT,
        description: "How to render colors",
        options: [
            { label: "Text color", value: RenderType.FOREGROUND, default: true },
            { label: "Block nearby", value: RenderType.BLOCK },
            { label: "Background color", value: RenderType.BACKGROUND },
        ],
    },
    enableShortHexCodes: {
        type: OptionType.BOOLEAN,
        description: "Enable 3 char hex-code like #39f",
        default: true,
        restartNeeded: true,
    },
    blockView: {
        type: OptionType.SELECT,
        description: "Where to display colored block",
        options: [
            { label: "Right side", value: BlockDisplayType.RIGHT, default: true },
            { label: "Left side", value: BlockDisplayType.LEFT },
            { label: "Both sides", value: BlockDisplayType.BOTH },
        ],
    },
});

function parseHexColor(raw: string): [number, number, number] | null {
    let hex = raw.trim().replace(/^#/, "");
    if (hex.length === 3 && settings.store.enableShortHexCodes) {
        hex = hex.split("").map(c => c + c).join("");
    }
    if (!/^[0-9a-fA-F]{6}$/.test(hex)) return null;
    return [
        parseInt(hex.slice(0, 2), 16),
        parseInt(hex.slice(2, 4), 16),
        parseInt(hex.slice(4, 6), 16),
    ];
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
    const rn = r / 255, gn = g / 255, bn = b / 255;
    const max = Math.max(rn, gn, bn), min = Math.min(rn, gn, bn);
    const l = (max + min) / 2;
    let h = 0, s = 0;
    if (max !== min) {
        const d = max - min;
        s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
        if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
        else if (max === gn) h = (bn - rn) / d + 2;
        else h = (rn - gn) / d + 4;
        h /= 6;
    }
    return [Math.round(h * 360), Math.round(s * 100), Math.round(l * 100)];
}

function formatColorSummary(raw: string): string | null {
    const rgb = parseHexColor(raw);
    if (!rgb) return null;
    const [r, g, b] = rgb;
    const [h, s, l] = rgbToHsl(r, g, b);
    const hex = `#${[r, g, b].map(v => v.toString(16).padStart(2, "0")).join("")}`;
    return `${hex} | rgb(${r}, ${g}, ${b}) | hsl(${h}, ${s}%, ${l}%)`;
}

const RENDER_LABELS: Record<number, string> = {
    [RenderType.FOREGROUND]: "Text color",
    [RenderType.BLOCK]: "Block nearby",
    [RenderType.BACKGROUND]: "Background color",
};

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "MessageColors",
    description: "Displays color codes like #FF0042 inside of messages",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "Hen", id: "279266228151779329" }],
    settings,

    start() {
        removeDeco = ui.messageDecorations.add("message-colors", {
            label: "Message Colors",
            renderType: settings.store.renderType,
            onClick(event) {
                const msg = event.channelId && event.messageId
                    ? stores.message(event.channelId, event.messageId)
                    : undefined;
                const content = String(msg?.content ?? "");
                const matches = content.match(/#(?:[0-9a-fA-F]{6}|[0-9a-fA-F]{3})\b/g) ?? [];
                const summaries = [...new Set(matches)]
                    .map(formatColorSummary)
                    .filter((s): s is string => s !== null);

                if (summaries.length > 0) {
                    const out = summaries.join("\n");
                    native.copyToClipboard?.(out);
                    ui.modals.alert("Message Colors", out);
                    native.showToast?.(`Copied ${summaries.length} color value(s).`, "success");
                    return;
                }

                const next = ((Number(settings.store.renderType) || 0) + 1) % 3 as 0 | 1 | 2;
                settings.store.renderType = next;
                native.showToast?.(`MessageColors render mode: ${RENDER_LABELS[next]}`, "info");
            },
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },

    commands: [
        {
            name: "color",
            description: "Inspect and convert a hex color code into RGB and HSL",
            usage: "/color <#hex>",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                const rgb = parseHexColor(raw);
                if (!rgb) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /color <#rrggbb or #rgb>");
                    return { cancel: true };
                }
                const [r, g, b] = rgb;
                const [h, s, l] = rgbToHsl(r, g, b);
                const hex = `#${[r, g, b].map(v => v.toString(16).padStart(2, "0")).join("")}`;
                const summary = `${hex} | rgb(${r}, ${g}, ${b}) | hsl(${h}, ${s}%, ${l}%)`;
                native.copyToClipboard?.(summary);
                messages.sendBotMessage(ctx.channelId, summary);
                return { cancel: true };
            },
        },
    ],
});
