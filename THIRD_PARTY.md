# Third-party code

Bundled JavaScript libraries and fonts, with version, licence and source. Each
keeps its licence file next to it. Rust dependencies are checked by cargo-deny
(`deny.toml`) and are not listed here.

| Component | Version | Licence | Source | Location |
|---|---|---|---|---|
| Noto Sans (test fixture font, not shipped) | 2.015 | OFL-1.1 | https://github.com/notofonts/notofonts.github.io (412a7edb2c8c535d1066157e5b17e661fd5591fe) | fixtures/fonts/ |
| Noto Sans JP (test fixture font, not shipped) | 2.004 | OFL-1.1 | https://github.com/notofonts/noto-cjk (f8d157532fbfaeda587e826d4cd5b21a49186f7c) | fixtures/fonts/ |
| Apache ECharts | 6.1.0 | Apache-2.0 (NOTICE; embeds d3 under BSD-3-Clause) | npm `echarts` | crates/islands/bundles/echarts/ |
| zrender | 6.1.0 | BSD-3-Clause | npm `zrender` (inside the ECharts bundle) | crates/islands/bundles/echarts/ |
| tslib | 2.3.0 | 0BSD | npm `tslib` (inside the ECharts bundle) | crates/islands/bundles/echarts/ |
| Vega | 6.4.0 | BSD-3-Clause | npm `vega` | crates/islands/bundles/vega/ |
| Vega-Lite | 6.5.0 | BSD-3-Clause | npm `vega-lite` | crates/islands/bundles/vega/ |
| Vega's 51 bundled dependencies | per lockfile | BSD-3-Clause, ISC, Unlicense (robust-predicates) | npm | crates/islands/bundles/vega/THIRD_PARTY_LICENSES.txt |
| QuickJS-ng (patched, via rquickjs-sys) | 0.16.2 (rquickjs-sys 0.14.0) | MIT | https://github.com/quickjs-ng/quickjs, https://crates.io/crates/rquickjs-sys | vendor/rquickjs-sys/ (changes in PATCHES.md) |
| WHATWG IDL (DOM, HTML, URL, Encoding, Console, Web IDL) | webref 09f7739 | BSD-3-Clause (IDL in source code; specs CC-BY-4.0) | https://github.com/w3c/webref (`ed/idl/`) | crates/webidl/idl/ (LICENSE-WHATWG-BSD-3-Clause) |
| W3C IDL (CSSOM, CSSOM View, CSS Conditional Rules, CSS Font Loading, requestIdleCallback, Web Cryptography, Device Orientation, Geometry, HR Time, Pointer Events, Pointer Lock, Resize Observer, SVG 2, Touch Events, UI Events) | webref 09f7739 | W3C Software and Document License 2023 | https://github.com/w3c/webref (`ed/idl/`) | crates/webidl/idl/ (LICENSE-W3C-software-and-document-2023) |
| w3c/webref | 09f7739 | MIT | https://github.com/w3c/webref | crates/webidl/idl/LICENSE-webref-MIT |
| web-platform-tests (test suite, not shipped) | 8b4b06ff | BSD-3-Clause | https://github.com/web-platform-tests/wpt | wpt/tests/ (LICENSE.md) |
| Real-world suite libraries, incl. Alpine.js 3.17.5 (test fixtures, not shipped) | per manifest | per library | fixtures/real-world/manifest.toml | fixtures/real-world/lib/ (fixtures/THIRD_PARTY-fixtures.md) |
| Bootstrap (test data, not shipped) | 5.3.8 | MIT | npm `bootstrap` (`dist/css/bootstrap.min.css`, `dist/css/bootstrap-reboot.css`), https://github.com/twbs/bootstrap | crates/surimono/tests/data/libs/bootstrap-5.3.8/ (LICENSE) |
| Pico CSS (test data, not shipped) | 2.1.1 | MIT | npm `@picocss/pico` (`css/pico.min.css`, `css/pico.classless.min.css`), https://github.com/picocss/pico | crates/surimono/tests/data/libs/pico-2.1.1/ (LICENSE.md) |
| Tailwind CSS, compiled output (test data, not shipped) | 3.4.17 | MIT | npm `tailwindcss` (output of its build for a small page), https://github.com/tailwindlabs/tailwindcss | crates/surimono/tests/data/libs/tailwindcss-3.4.17/ (LICENSE) |
| Tailwind CSS preflight (test data, not shipped) | 4.1.11 | MIT | npm `tailwindcss` (`preflight.css`), https://github.com/tailwindlabs/tailwindcss | crates/surimono/tests/data/libs/tailwindcss-4.1.11/ (LICENSE) |
| github-markdown-css (test data, not shipped) | 5.8.1 | MIT | npm `github-markdown-css` (`github-markdown.css`), https://github.com/sindresorhus/github-markdown-css | crates/surimono/tests/data/libs/github-markdown-css-5.8.1/ (license) |
| water.css (test data, not shipped) | 2.1.1 | MIT | npm `water.css` (`out/water.min.css`), https://github.com/kognise/water.css | crates/surimono/tests/data/libs/water.css-2.1.1/ (LICENSE.md) |
| sanitize.css (test data, not shipped) | 13.0.0 | CC0-1.0 | npm `sanitize.css` (`sanitize.css`), https://github.com/csstools/sanitize.css | crates/surimono/tests/data/libs/sanitize.css-13.0.0/ (LICENSE.md) |
| Sprockets (the digest pattern its server strips from an asset path, one regular expression) | 4.4.1 | MIT, Copyright (c) 2014-2019 Sam Stephenson and Joshua Peek | https://github.com/rails/sprockets (`Sprockets::Server#path_fingerprint`) | bindings/ruby/lib/surimono/rails.rb (`FINGERPRINT`, notice in the comment) |
| Propshaft (a three-line stand-in for `Propshaft::Asset.extract_path_and_digest`; test only, not shipped) | 1.3.2 | MIT, Copyright (c) 2021 Basecamp | https://github.com/rails/propshaft | bindings/ruby/test/rails_test.rb (notice in the comment) |
