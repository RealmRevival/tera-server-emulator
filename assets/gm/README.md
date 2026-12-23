# GM command catalog

`commands.tsv` lists the GM console command keywords (551 commands). The `tera-assets` crate embeds it; the server, the launcher's GM page and `tera-codegen progress` read it from there.

| Column | Meaning |
| --- | --- |
| `command` | Keyword without the `/@` prefix |
| `source` | `std` for a standard GM console keyword, `own` for one of this emulator |
| `category` | Category ID from `categories.tsv` |
| `scope` | `out` for diagnostics, anti-cheat and billing commands the emulator will not implement |
| `params` | `name:int:min:max:default` or `name:text:::default`, separated by `;`. A `?` after the name marks an optional parameter. Only implemented commands list their parameters |
| `usage` | Documented argument syntax (189 commands documented); empty when not documented |
| `summary` | One-line description of the command |

`tera_assets::gm::IMPLEMENTED` lists the commands the server runs. Type them in game chat with `/@level 70` or `@level 70`, or send them from the launcher's **GM Commands** page. Switches such as `nodie`, `invincible` and `nocool` take `on` or `off` (toggle without it); both run inside the target character's session. Commands act on the issuing or selected character. Variants that act on another character are reached by choosing that character as the launcher target.

The descriptions name the behaviour of each command in this emulator.
