const { OptionType, definePlugin, definePluginSettings, ui, messages, stores, native } = equicord;

const settings = definePluginSettings({
    myUnits: {
        type: OptionType.SELECT,
        description: "the units you use and want things converted to. defaults to imperial",
        options: [
            { default: true, label: "Imperial", value: "imperial" },
            { label: "Metric", value: "metric" },
        ],
    },
});

const UNIT_RE = /(-?\d+(?:\.\d+)?)\s*(°?[cf]|km|mi|m|ft|cm|in|kg|lbs?|lb|oz|g|l|gal)\b/gi;

function convertToken(val: number, rawUnit: string, target: "imperial" | "metric"): string | null {
    const u = rawUnit.toLowerCase().replace("°", "");
    const fmt = (n: number) => Number(n.toFixed(2)).toString();
    if (target === "imperial") {
        switch (u) {
            case "c": return `${fmt(val * 9 / 5 + 32)} °F`;
            case "km": return `${fmt(val * 0.621371)} mi`;
            case "m": return `${fmt(val * 3.28084)} ft`;
            case "cm": return `${fmt(val * 0.393701)} in`;
            case "kg": return `${fmt(val * 2.20462)} lb`;
            case "g": return `${fmt(val * 0.035274)} oz`;
            case "l": return `${fmt(val * 0.264172)} gal`;
            default: return null;
        }
    } else {
        switch (u) {
            case "f": return `${fmt((val - 32) * 5 / 9)} °C`;
            case "mi": return `${fmt(val * 1.60934)} km`;
            case "ft": return `${fmt(val * 0.3048)} m`;
            case "in": return `${fmt(val * 2.54)} cm`;
            case "lb":
            case "lbs": return `${fmt(val * 0.453592)} kg`;
            case "oz": return `${fmt(val * 28.3495)} g`;
            case "gal": return `${fmt(val * 3.78541)} L`;
            default: return null;
        }
    }
}

function convertText(text: string, overrideTarget?: "imperial" | "metric"): string[] {
    const target = overrideTarget ?? (settings.store.myUnits === "metric" ? "metric" : "imperial");
    const results: string[] = [];
    for (const m of text.matchAll(UNIT_RE)) {
        const val = Number(m[1]);
        const converted = convertToken(val, m[2], target);
        if (converted) results.push(`${m[0]} = ${converted}`);
    }
    return results;
}

let removePopover: (() => void) | null = null;

definePlugin({
    name: "UnitConverter",
    description: "Converts metric units to Imperal units and vice versa",
    tags: ["Utility"],
    authors: [{ name: "sadan", id: "521819891141967883" }],
    settings,

    start() {
        removePopover = ui.messagePopover.add("unit-converter", {
            label: "Convert Units",
            myUnits: settings.store.myUnits,
            onClick(event) {
                const msg = event.channelId && event.messageId
                    ? stores.message(event.channelId, event.messageId)
                    : undefined;
                const text = String(msg?.content || "").trim() || (native.readClipboard?.() || "").trim();
                if (!text) {
                    native.showToast?.("UnitConverter: no message text to convert.", "warning");
                    return;
                }
                const preferred = settings.store.myUnits === "metric" ? "metric" : "imperial";
                const fallback = preferred === "metric" ? "imperial" : "metric";
                let conversions = convertText(text, preferred);
                let targetUsed: "imperial" | "metric" = preferred;
                if (conversions.length === 0) {
                    conversions = convertText(text, fallback);
                    targetUsed = fallback;
                }
                if (conversions.length === 0) {
                    native.showToast?.("UnitConverter: no convertible units found in message.", "info");
                    return;
                }
                const inline = conversions.join(" | ");
                native.copyToClipboard?.(inline);
                ui.modals.alert(
                    `Unit Conversions (→ ${targetUsed})`,
                    `${conversions.map(c => `• ${c}`).join("\n")}\n\nCopied to clipboard.`,
                );
                native.showToast?.(inline, "success");
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "convert",
            description: "Convert metric/imperial measurements in text",
            usage: "/convert <value unit>",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /convert <e.g. 100km or 72F>");
                    return { cancel: true };
                }
                const conversions = convertText(raw);
                if (conversions.length === 0) {
                    messages.sendBotMessage(ctx.channelId, `No convertible units found for target "${settings.store.myUnits}".`);
                    return { cancel: true };
                }
                const out = conversions.join(" | ");
                native.copyToClipboard?.(out);
                messages.sendBotMessage(ctx.channelId, out);
                return { cancel: true };
            },
        },
    ],
});
