---
name: rpodder
description: A self-hosted gpodder sync server whose web UI reads as a library card catalog you own.
colors:
  ground: "#e8ebe5"
  panel: "#fcfcf9"
  panel-2: "#f2f4ef"
  sunk: "#f6f7f3"
  ink: "#1a201d"
  ink-2: "#47524c"
  ink-3: "#5f6b64"
  rule: "#d3d9d1"
  rule-strong: "#b3bdb3"
  card-rule: "#c6d6e8"
  shell: "#1c4436"
  shell-2: "#24533f"
  shell-ink: "#f0f5f1"
  shell-ink-2: "#b5cbbf"
  primary: "#1d6a50"
  primary-hover: "#175a43"
  primary-ink: "#ffffff"
  primary-soft: "#d9eae1"
  red: "#bf3a2c"
  red-soft: "#f7e1dc"
  brass: "#7f611d"
  brass-soft: "#f0e6cc"
  danger: "#b0261d"
  danger-soft: "#f8dfdc"
  success: "#24724a"
  warning: "#8a5a00"
  warning-soft: "#f6e8c8"
  group-1: "#2c7a58"
  group-2: "#2d5c9a"
  group-3: "#7c3a6c"
  group-4: "#9a6210"
typography:
  display:
    fontFamily: "'Atkinson Hyperlegible Next Variable', ui-sans-serif, system-ui, sans-serif"
    fontSize: "2.25rem"
    fontWeight: 700
    lineHeight: 1.08
    letterSpacing: "-0.03em"
  headline:
    fontFamily: "'Atkinson Hyperlegible Next Variable', ui-sans-serif, system-ui, sans-serif"
    fontSize: "1.75rem"
    fontWeight: 700
    lineHeight: 1.25
    letterSpacing: "-0.02em"
  title:
    fontFamily: "'Atkinson Hyperlegible Next Variable', ui-sans-serif, system-ui, sans-serif"
    fontSize: "1rem"
    fontWeight: 700
    lineHeight: 1.5
  body:
    fontFamily: "'Atkinson Hyperlegible Next Variable', ui-sans-serif, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 400
    lineHeight: 1.5
  body-sm:
    fontFamily: "'Atkinson Hyperlegible Next Variable', ui-sans-serif, system-ui, sans-serif"
    fontSize: "0.875rem"
    fontWeight: 400
    lineHeight: 1.43
  label:
    fontFamily: "'Atkinson Hyperlegible Next Variable', ui-sans-serif, system-ui, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: 600
    lineHeight: 1.4
  data:
    fontFamily: "'Atkinson Hyperlegible Mono Variable', ui-monospace, monospace"
    fontSize: "0.75rem"
    fontWeight: 400
    letterSpacing: "-0.01em"
    fontFeature: "'tnum' 1"
  stamp:
    fontFamily: "'Atkinson Hyperlegible Mono Variable', ui-monospace, monospace"
    fontSize: "0.6875rem"
    fontWeight: 600
    letterSpacing: "0.04em"
rounded:
  hairline: "2px"
  stamp: "3px"
  sm: "4px"
  card: "6px"
  full: "9999px"
spacing:
  xs: "6px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "24px"
  2xl: "32px"
components:
  button-primary:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.primary-ink}"
    typography: "{typography.label}"
    rounded: "{rounded.card}"
    padding: "0 14.4px"
    height: "36px"
  button-primary-hover:
    backgroundColor: "{colors.primary-hover}"
  button-secondary:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.ink}"
    rounded: "{rounded.card}"
    padding: "0 14.4px"
    height: "36px"
  button-secondary-hover:
    backgroundColor: "{colors.panel-2}"
  button-quiet:
    textColor: "{colors.ink-2}"
    rounded: "{rounded.card}"
    padding: "0 14.4px"
    height: "36px"
  button-quiet-hover:
    backgroundColor: "{colors.panel-2}"
    textColor: "{colors.ink}"
  button-danger:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.danger}"
    rounded: "{rounded.card}"
    height: "36px"
  button-danger-hover:
    backgroundColor: "{colors.danger-soft}"
  button-sm:
    padding: "0 10.4px"
    height: "30px"
  play-button:
    textColor: "{colors.primary}"
    rounded: "{rounded.full}"
    size: "36px"
  play-button-loaded:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.primary-ink}"
    rounded: "{rounded.full}"
    size: "36px"
  field:
    backgroundColor: "{colors.sunk}"
    textColor: "{colors.ink}"
    rounded: "{rounded.card}"
    padding: "0 12px"
    height: "38px"
  panel:
    backgroundColor: "{colors.panel}"
    rounded: "{rounded.card}"
  catalog-card:
    backgroundColor: "{colors.panel}"
    rounded: "{rounded.card}"
    padding: "24px"
  tag:
    typography: "{typography.label}"
    rounded: "{rounded.sm}"
    padding: "0 8px"
    height: "22px"
  tag-brass:
    backgroundColor: "{colors.brass-soft}"
    textColor: "{colors.brass}"
    rounded: "{rounded.sm}"
  stamp:
    typography: "{typography.stamp}"
    rounded: "{rounded.stamp}"
    padding: "0 6.4px"
    height: "20px"
  shell-bar:
    backgroundColor: "{colors.shell}"
    textColor: "{colors.shell-ink}"
    height: "56px"
  cover:
    backgroundColor: "{colors.panel-2}"
    rounded: "{rounded.sm}"
    size: "56px"
---

# Design System: rpodder

<!-- impeccable:design-map -->
Name: rpodder
Colors: primary: shell #1c4436; secondary: red #bf3a2c; tertiary: brass #7f611d; neutral: ground #e8ebe5; status: danger #b0261d; group: group-1 #2c7a58; primary: shell-2 #24533f (+24 more in the sidecar)
Fonts: Atkinson Hyperlegible Next Variable (display, headline, title, body, body-sm, label); Atkinson Hyperlegible Mono Variable (data, stamp)
Spacing: xs 6px, sm 8px, md 12px, lg 16px, xl 24px, 2xl 32px
Radius: hairline 2px, stamp 3px, sm 4px, card 6px, full 9999px
North Star: "The Reading Room Catalog"
Rules:
- The Red Line Rule. Catalog Red is a rule, not a fill.
- The Brass Counts Rule. Numbers that count a collection and the letters that file it are brass mono.
- The Same Room Rule. Every token has a night value with the same role.
- The Mono Is Data Rule. Mono is used only for values a machine produced or a person would copy: URLs, times, counts, ids.
- The Scale and Weight Rule. Hierarchy comes from size and weight (400 / 600 / 700) in one family, and from ink-2 / ink-3 for recession.
- The Shared Baseline Rule. Covers in a list are one fixed size, so the titles line up.
- The True Scale Rule. When durations are drawn, they share one scale per view (the longest item sets 100%), so a short episode looks short.
- The Flat Rows Rule. Rows, slips, list panels and form cards carry no shadow.
Elevation:
- Rest lift: --shadow
- Floating: --shadow-lift
Don't:
- Don't fill buttons or large areas with Catalog Red.
- Don't use glass, backdrop blur or gradients.
- Don't use shadows on rows, slips or list panels, and don't use hard offset shadows anywhere.
- Don't introduce a second display typeface or set headings, labels or prose in mono.
- Don't use uppercase letter-spaced labels above headings.
- Don't use a stamp as a decorative or section label.
- Don't put the theme switch or personal settings in the shell bar.
- Don't show a dark album-art wall with a neon accent, or a grey admin-dashboard look.
Do:
- Do take every colour from the CSS variables in `web/src/app.css` so both lightings follow.
- Do set feed URLs, durations, dates, counts and ids in the mono `data` style with tabular numerals.
- (+6 more)
Map: web/src/lib/components/Lamp.svelte
Map: web/src/app.css
Full: .impeccable/design-full.md (read a section when you need its detail)
