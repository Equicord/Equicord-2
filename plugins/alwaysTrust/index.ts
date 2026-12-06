const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    domain: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Remove the untrusted domain popup when opening links",
        restartNeeded: true,
    },
    file: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Remove the 'Potentially Dangerous Download' popup when opening links",
        restartNeeded: true,
    },
    noDeleteSafety: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Removes the enter server name requirement when deleting a server",
        restartNeeded: true,
    },
    confirmModal: {
        type: OptionType.BOOLEAN,
        description: 'Should a "are you sure you want to delete" modal be shown?',
        default: true,
    },
});

const UNTRUSTED_ATTACHMENT_FLAGS = 1 << 3; // IS_REMIX / suspicious flags when applicable

definePlugin({
    name: "AlwaysTrust",
    description: "Removes the annoying untrusted domain and suspicious file popup",
    authors: [
        { name: "zt", id: "289556910426816513" },
        { name: "trey", id: "354427199023218689" },
    ],
    tags: ["Utility"],
    settings,

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (!settings.store.file || !Array.isArray(msg?.attachments)) return;
            let changed = false;
            for (const att of msg.attachments) {
                if (att && typeof att.flags === "number" && (att.flags & UNTRUSTED_ATTACHMENT_FLAGS) !== 0) {
                    att.flags &= ~UNTRUSTED_ATTACHMENT_FLAGS;
                    changed = true;
                }
            }
            if (changed) return msg;
        },
    },
});
