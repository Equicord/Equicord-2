const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const settings = definePluginSettings({
    scanQr: {
        type: OptionType.COMPONENT,
        description: "Scan a QR code",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "login-with-qr-scan",
                label: "Scan QR Code",
                action: "scan-qr",
            };
        },
        onAction(action: string) {
            if (action === "scan-qr") {
                native.showToast?.("QR login scanner requires Discord Remote Auth QR payload.");
            }
        },
    },
});

definePlugin({
    name: "LoginWithQR",
    description: "Allows you to login to another device by scanning a login QR code, just like on mobile!",
    tags: ["Utility"],
    authors: [{ name: "Nexpid", id: "853550207039832084" }],
    settings,
});
