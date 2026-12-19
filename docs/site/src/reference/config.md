# Configuration reference

Generated from the real config schema
(`hbr_model::config_json_schema`, schema `hbr-config-v1`).
The layered stack resolves defaults < user config < `hobereau.toml`
< `hobereau.local.toml` < `HBR_*` env < CLI flags.

| key | type | default | description |
|---|---|---|---|
| `build` | object | - | |
| `build.jobs` | integer | - |  |
| `cache` | object | - | |
| `cache.dir` | string | - |  |
| `cache.verify` | boolean | - |  |
| `destinations` | object | - | reserved for a later milestone; carries no keys yet |
| `link` | object | - | |
| `link.backend` | string | - |  |
| `link.peregrine` | string | - |  |
| `macros` | object | - | |
| `macros.trusted` | array | - |  |
| `plugins` | object | - | out-of-process plugin declarations (HM-112): one object per plugin with url (local path or file://), the pinned BLAKE3 digest, the granted capabilities and the actions.<name> sub-tables |
| `project` | object | - | |
| `project.bundle_identifier` | string | - |  |
| `project.min_os` | string | - |  |
| `project.name` | string | - |  |
| `project.platforms` | array | - |  |
| `schema_version` | object | - | |
| `scripts` | object | - | |
| `scripts.mode` | string | - |  |
| `signing` | object | - | reserved for a later milestone; carries no keys yet |
| `targets` | object | - | reserved for a later milestone; carries no keys yet |
| `toolchain` | object | - | |
| `toolchain.developer_dir` | string | - |  |
| `unstable` | object | - | reserved for a later milestone; carries no keys yet |

Every writable key is surface-checked by `hobereau config set`; the
manifest and the `HBR_*` env keep their precedence over the user
layer.
