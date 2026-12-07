const { definePlugin, styles } = equicord;

const STYLE_ID = "full-vc-pfp";
const STYLE_CSS = `
div[data-selenium-video-tile] div[role="img"] {
    width: 100% !important;
    height: 100% !important;
    border-radius: unset !important;
    background: center / contain no-repeat;
    background-image: var(--full-res-avatar);
}
div[data-selenium-video-tile] div[role="img"] > * {
    display: none;
}
`;

definePlugin({
    name: "FullVCPFP",
    description: "Makes avatars take up the entire vc tile",
    tags: ["Appearance", "Voice"],
    authors: [{ name: "mochie", id: "1043599230247374869" }],

    start() {
        styles.register(STYLE_ID, STYLE_CSS);
    },

    stop() {
        styles.unregister(STYLE_ID);
    },
});
