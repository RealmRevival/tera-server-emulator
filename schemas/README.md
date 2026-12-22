# Protocol schemas

All GF 115.02 declarative packet layouts live in this directory. The Rust build discovers every `.prot` file here and generates packet records, codecs and fixture dispatch from them. No per-domain paths are needed.

During the C# to Rust migration, a file with the exact comment `# csharp: handwritten` is parsed and checked for duplicate definitions by both generators and emits only Rust codecs. Existing handwritten C# codecs remain the compatibility baseline until retired. Do not copy schemas into the Rust crate. The protocol progress report counts shared layouts, including those with handwritten C# codecs.

Both generators reject duplicate type/packet names across files, duplicate fields and unclosed definitions. The shared `bytes` type writes a zero offset for an empty value; `blob` preserves an absolute offset even when empty. Both use a 16-bit offset and length. Arrays use count and absolute offset, with linked entries. `stamp` is the 32-bit send counter and 32-bit checksum that some client requests carry after the header; decoding skips it and encoding writes zeros.

To validate changes, run `cargo test -p tera-protocol --locked` and `dotnet run --project tools/Tera.Codegen -- all`. Existing cross-language wire fixtures must stay byte-identical. New layouts should be introduced here rather than in handwritten serializers. Remove the temporary C# marker and legacy generator only as their callers are migrated or retired.
