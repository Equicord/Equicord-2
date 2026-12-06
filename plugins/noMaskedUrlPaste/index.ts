const { definePlugin } = equicord;

const MASKED_LINK_RE = /\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g;

function unmaskRedundantLinks(content: string): string {
    return content.replace(MASKED_LINK_RE, (full, label: string, url: string) => {
        // When text matches the URL or looks like accidental masked paste, unwrap cleanly.
        const trimmed = label.trim();
        if (trimmed === url || /^https?:\/\//i.test(trimmed)) return url;
        return full;
    });
}

definePlugin({
    name: "NoMaskedUrlPaste",
    description: "Pasting a link while having text selected will not paste as masked URL",
    authors: [{ name: "CatNoir", id: "260371016348336128" }],
    tags: ["Chat", "Utility"],

    onBeforeMessageSend(_channelId, message) {
        if (typeof message.content === "string" && message.content.includes("](")) {
            message.content = unmaskRedundantLinks(message.content);
        }
    },

    onBeforeMessageEdit(_channelId, _messageId, message) {
        if (typeof message.content === "string" && message.content.includes("](")) {
            message.content = unmaskRedundantLinks(message.content);
        }
    },
});
