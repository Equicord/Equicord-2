import type { Snowflake } from "./ids";
import type { User } from "./user";

export interface Ready {
    user: Pick<User, "id">;
}

export interface TypingStart {
    guild_id?: Snowflake;
}
