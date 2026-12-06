const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const tarExtMatcher = /\.tar\.\w+$/;

const settings = definePluginSettings({
    anonymiseByDefault: {
        description: "Whether to anonymise file names by default",
        type: OptionType.BOOLEAN,
        default: true,
    },
    spoilerMessages: {
        description: "Spoiler messages",
        type: OptionType.BOOLEAN,
        default: false,
    },
    method: {
        description: "Anonymising method",
        type: OptionType.SELECT,
        options: [
            { label: "Random Characters", value: 0, default: true },
            { label: "Consistent", value: 1 },
            { label: "Timestamp", value: 2 },
            { label: "Date", value: 3 },
        ],
    },
    randomisedLength: {
        description: "Random characters length",
        type: OptionType.NUMBER,
        default: 7,
    },
    consistent: {
        description: "Consistent filename",
        type: OptionType.STRING,
        default: "image",
    },
    dateFormat: {
        description: "Date format (YYYY, MM, DD, HH, mm, ss, SSS are supported)",
        type: OptionType.STRING,
        default: "YYYY-MM-DD_HH-mm-ss-SSS",
    },
});

function anonymiseName(originalFileName: string): string {
    const hadSpoiler = originalFileName.startsWith("SPOILER_");
    const cleanName = hadSpoiler ? originalFileName.slice("SPOILER_".length) : originalFileName;
    const tarMatch = tarExtMatcher.exec(cleanName);
    const extIdx = tarMatch?.index ?? cleanName.lastIndexOf(".");
    const ext = extIdx !== -1 ? cleanName.slice(extIdx) : "";
    const addSpoiler = (s: string) =>
        (settings.store.spoilerMessages || hadSpoiler) && !s.startsWith("SPOILER_") ? `SPOILER_${s}` : s;

    if (!settings.store.anonymiseByDefault) {
        return addSpoiler(cleanName);
    }

    switch (settings.store.method) {
        case 0: {
            const chars = "0123456789bdfhjkmnpqrstvwxz";
            const len = Math.max(1, Number(settings.store.randomisedLength) || 7);
            let out = "";
            for (let i = 0; i < len; i++) out += chars[Math.floor(Math.random() * chars.length)];
            return addSpoiler(out + ext);
        }
        case 1:
            return addSpoiler((settings.store.consistent || "image") + ext);
        case 2:
            return addSpoiler(Date.now().toString() + ext);
        case 3: {
            const now = new Date();
            const fmt = (settings.store.dateFormat || "YYYY-MM-DD_HH-mm-ss-SSS")
                .replace(/YYYY/g, now.getFullYear().toString())
                .replace(/MM/g, (now.getMonth() + 1).toString().padStart(2, "0"))
                .replace(/DD/g, now.getDate().toString().padStart(2, "0"))
                .replace(/HH/g, now.getHours().toString().padStart(2, "0"))
                .replace(/mm/g, now.getMinutes().toString().padStart(2, "0"))
                .replace(/ss/g, now.getSeconds().toString().padStart(2, "0"))
                .replace(/SSS/g, now.getMilliseconds().toString().padStart(3, "0"));
            return addSpoiler((fmt || Date.now().toString()) + ext);
        }
        default:
            return addSpoiler(originalFileName);
    }
}

definePlugin({
    name: "AnonymiseFileNames",
    description: "Anonymise uploaded file names",
    authors: [{ name: "fawn", id: "336678828233588736" }],
    tags: ["Privacy", "Utility"],
    settings,

    onBeforeMessageSend(_channelId, message) {
        const m = message.content?.trim().match(/^\/spoiler(?:\s+(true|false|on|off))?$/i);
        if (!m) return;
        const val = m[1]?.toLowerCase();
        settings.store.spoilerMessages =
            val === "true" || val === "on"
                ? true
                : val === "false" || val === "off"
                    ? false
                    : !settings.store.spoilerMessages;
        native.showToast?.(settings.store.spoilerMessages ? "Spoiler enabled!" : "Spoiler disabled!");
        return { cancel: true };
    },

    onBeforeRestRequest(req) {
        if (req.method !== "POST" || !req.body || typeof req.body !== "object") return;
        if (/^\/channels\/\d+\/attachments$/.test(req.url) && Array.isArray(req.body.files)) {
            for (const f of req.body.files) {
                if (f && typeof f.filename === "string") {
                    f.filename = anonymiseName(f.filename);
                }
            }
        } else if (/^\/channels\/\d+\/messages$/.test(req.url) && Array.isArray(req.body.attachments)) {
            for (const att of req.body.attachments) {
                if (att && typeof att.filename === "string") {
                    att.filename = anonymiseName(att.filename);
                }
            }
        }
    },
});
