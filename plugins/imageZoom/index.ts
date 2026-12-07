const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const settings = definePluginSettings({
    saveZoomValues: { type: OptionType.BOOLEAN, description: "Whether to save zoom and lens size values", default: true },
    invertScroll: { type: OptionType.BOOLEAN, description: "Invert scroll", default: true },
    nearestNeighbour: { type: OptionType.BOOLEAN, description: "Use Nearest Neighbour Interpolation when scaling images", default: false },
    square: { type: OptionType.BOOLEAN, description: "Make the lens square", default: false },
    zoom: { description: "Zoom of the lens", type: OptionType.SLIDER, markers: [1, 5, 10, 20, 30, 40, 50], default: 2, stickToMarkers: false },
    size: { description: "Radius / Size of the lens", type: OptionType.SLIDER, markers: [50, 100, 250, 500, 750, 1000], default: 100, stickToMarkers: false },
    zoomSpeed: { description: "How fast the zoom / lens size changes", type: OptionType.SLIDER, markers: [0.1, 0.5, 1, 2, 3, 4, 5], default: 0.5, stickToMarkers: false },
});

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "ImageZoom",
    description: "Lets you zoom in to images and gifs. Use scroll wheel to zoom in and shift + scroll wheel to increase lens radius / size",
    tags: ["Media", "Utility"],
    authors: [{ name: "Syncxv", id: "549244932213309442" }],
    settings,

    start() {
        removeMenu = ui.contextMenus.add("image-context", {
            icon: "icons/MagnifyingGlassPlus.svg",
            id: "vc-image-zoom-settings",
            label: "ImageZoom Settings",
            onClick() {
                const body = [
                    `Zoom: ${settings.store.zoom}x (speed: ${settings.store.zoomSpeed})`,
                    `Lens Size: ${settings.store.size}px (${settings.store.square ? "square" : "circle"})`,
                    `Interpolation: ${settings.store.nearestNeighbour ? "Nearest Neighbour" : "Smooth"}`,
                    `Invert Scroll: ${settings.store.invertScroll ? "ON" : "OFF"} | Save Values: ${settings.store.saveZoomValues ? "ON" : "OFF"}`,
                ].join("\n");
                ui.modals.confirm({
                    title: "ImageZoom Settings",
                    body,
                    confirmText: "Reset Zoom Defaults",
                    onConfirm() {
                        settings.store.zoom = 2;
                        settings.store.size = 100;
                        settings.store.zoomSpeed = 0.5;
                        settings.store.square = false;
                        settings.store.nearestNeighbour = false;
                        native.showToast?.("ImageZoom: reset zoom and lens settings to defaults", "success");
                    },
                });
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
