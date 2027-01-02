import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    position: {
        type: OptionType.SELECT,
        description: "Edge of the window the server list sits on",
        options: [
            { label: "Top", value: "top", default: true },
            { label: "Bottom", value: "bottom" },
        ],
    },
    alignment: {
        type: OptionType.SELECT,
        description: "Where the servers gather while the row has room to spare",
        options: [
            { label: "Start", value: "start", default: true },
            { label: "Center", value: "center" },
            { label: "End", value: "end" },
        ],
    },
    reverse: {
        type: OptionType.BOOLEAN,
        description: "Run the row from right to left",
        default: false,
    },
});

export default definePlugin({
    name: "HorizontalServerList",
    description: "Shows the server list as a row along the top or bottom of the window",
    tags: ["Organisation", "Servers", "Appearance"],
    authors: [EquicordDevs.nolifepops],
    settings,
});
