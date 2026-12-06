const { definePlugin } = equicord;

const UNIT_SEC: Record<string, number> = {
    s: 1, sec: 1, secs: 1, second: 1, seconds: 1,
    m: 60, min: 60, mins: 60, minute: 60, minutes: 60,
    h: 3600, hr: 3600, hrs: 3600, hour: 3600, hours: 3600,
    d: 86400, day: 86400, days: 86400,
    w: 604800, wk: 604800, wks: 604800, week: 604800, weeks: 604800,
};

const TZ_OFFSETS: Record<string, number> = {
    UTC: 0, GMT: 0,
    EST: -5, EDT: -4, CST: -6, CDT: -5, MST: -7, MDT: -6, PST: -8, PDT: -7,
    CET: 1, CEST: 2, EET: 2, EEST: 3, BST: 1, IST: 5.5, JST: 9, KST: 9, AEST: 10, AEDT: 11,
};

function parseTimeExpr(expr: string, nowMs = Date.now()): { unix: number; style: string } | null {
    const trimmed = expr.trim();
    if (!trimmed) return null;

    // Relative duration: "24m", "2 hours", "1h 30m", "+15m", "-10m"
    const sign = trimmed.startsWith("-") ? -1 : 1;
    const body = trimmed.replace(/^[+-]\s*/, "");
    const durParts = [...body.matchAll(/(\d+(?:\.\d+)?)\s*(seconds?|secs?|s|minutes?|mins?|m|hours?|hrs?|h|days?|d|weeks?|wks?|w)\b/gi)];
    if (durParts.length > 0 && durParts.map(m => m[0]).join("").replace(/\s+/g, "").length >= body.replace(/\s+/g, "").length - 2) {
        let total = 0;
        for (const m of durParts) {
            const val = Number(m[1]);
            const mult = UNIT_SEC[m[2].toLowerCase()];
            if (!Number.isFinite(val) || !mult) return null;
            total += val * mult;
        }
        return { unix: Math.floor(nowMs / 1000) + Math.round(sign * total), style: "R" };
    }

    // Zoned wall-clock time: "UTC 02:45", "0300 GMT+2", "15:00 EST", "GMT-5 14:30"
    const tzFirst = trimmed.match(/^(?:(UTC|GMT)([+-]\d{1,2}(?::?\d{2})?)?|([A-Z]{2,5}))\s+(\d{1,2}):?(\d{2})$/i);
    const timeFirst = trimmed.match(/^(\d{1,2}):?(\d{2})\s+(?:(UTC|GMT)([+-]\d{1,2}(?::?\d{2})?)?|([A-Z]{2,5}))$/i);
    const m = tzFirst ?? timeFirst;
    if (m) {
        const hh = Number(tzFirst ? m[4] : m[1]);
        const mm = Number(tzFirst ? m[5] : m[2]);
        const baseTz = (tzFirst ? m[1] || m[3] : m[3] || m[5])?.toUpperCase() ?? "UTC";
        const offsetRaw = (tzFirst ? m[2] : m[4]) ?? "";
        if (hh > 23 || mm > 59) return null;
        let offsetHours: number | undefined = TZ_OFFSETS[baseTz];
        if (offsetRaw) {
            const om = offsetRaw.match(/^([+-])(\d{1,2})(?::?(\d{2}))?$/);
            if (!om) return null;
            const sgn = om[1] === "-" ? -1 : 1;
            offsetHours = sgn * (Number(om[2]) + Number(om[3] || 0) / 60);
        }
        if (offsetHours === undefined) return null;
        const now = new Date(nowMs);
        const utcMs = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate(), hh, mm, 0) - offsetHours * 3_600_000;
        const target = utcMs < nowMs - 60_000 ? utcMs + 86_400_000 : utcMs;
        return { unix: Math.floor(target / 1000), style: "t" };
    }

    return null;
}

function replaceTimeMentions(content: string): string {
    return content.replace(
        /@time\s+((?:[+-]?\d+(?:\.\d+)?\s*(?:seconds?|secs?|s|minutes?|mins?|m|hours?|hrs?|h|days?|d|weeks?|wks?|w)(?:\s+\d+(?:\.\d+)?\s*(?:seconds?|secs?|s|minutes?|mins?|m|hours?|hrs?|h|days?|d|weeks?|wks?|w))*)|(?:(?:UTC|GMT)(?:[+-]\d{1,2}(?::?\d{2})?)?|[A-Z]{2,5})\s+\d{1,2}:?\d{2}|\d{1,2}:?\d{2}\s+(?:(?:UTC|GMT)(?:[+-]\d{1,2}(?::?\d{2})?)?|[A-Z]{2,5}))/gi,
        (full, expr: string) => {
            const parsed = parseTimeExpr(expr);
            return parsed ? `<t:${parsed.unix}:${parsed.style}>` : full;
        },
    );
}

definePlugin({
    name: "BetterTimeMention",
    description: "Lets @time take durations like 24m or 2 hours and zoned times like UTC 02:45, 0300 GMT+2 or Europe/Berlin 15:00.",
    authors: [{ name: "creations", id: "209830981060788225" }],
    tags: ["Chat", "Utility"],

    onBeforeMessageSend(_channelId, message) {
        if (typeof message.content === "string" && message.content.toLowerCase().includes("@time")) {
            message.content = replaceTimeMentions(message.content);
        }
    },

    onBeforeMessageEdit(_channelId, _messageId, message) {
        if (typeof message.content === "string" && message.content.toLowerCase().includes("@time")) {
            message.content = replaceTimeMentions(message.content);
        }
    },
});
