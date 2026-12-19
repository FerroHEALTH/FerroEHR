---
name: console-i18n
description: Writes the words of a FerroHEALTH console as one typed message object per language, with the locale from the server, counts as functions, Intl formatting and validation messages as keys. Use when adding or changing any user-visible string, a language, a validation message or a date or number display in a console (app/<name>/ with a package.json and a Cargo.toml requiring laravel-rust).
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Console words and locales

The recipe in full is section 6 of `.claude/rules/console-laravel.md`.

## The catalogs

- `resources/js/lang/en.ts` defines the object and exports
  `type Messages`. Every other language is `const nl: Messages = { ... }`,
  so a missing key fails `npm run types:check`. Dutch and English ship.
- `lang/index.ts` exports `useMessages()`
  (`messages[usePage().props.locale]`), `locales` (each named in itself)
  and `isLocale`.
- A string that takes a value is a function. A count picks its form with
  `Intl.PluralRules` for the catalog's language:
  `tasks: (n: number) => ...`.
- `@ferrohealth/ui` brings its own words for its own components. Wrap the
  page in its `I18nProvider` with the page's locale; never re-translate a
  package string in the console.

## The locale

- The server keeps the locale in the session and shares it as `locale` on
  every page (`HandleInertiaRequests::share`), typed once in
  `resources/js/types/global.d.ts`.
- `<html lang>` comes from the root view on the first page and follows
  `router.on('navigate')` after (WCAG 2.2 SC 3.1.1).
- The language switch (the user menu's Language submenu) does
  `router.put('/language', { locale })` and then `router.replace` so the
  new head applies.

## Server messages

- Every validation rule carries a message key
  (`#[validate(required.message("language"))]`); the client maps the key
  through the catalog. A rule without a key shows the framework's English
  text, which is a defect.
- Strings the server renders (titles, exports) come from
  `lang/<locale>/<area>.json`, included per locale.

## Formatting

Numbers and dates go through `Intl.NumberFormat` and
`Intl.DateTimeFormat` in the page's locale (`useFormat()`). Times are
relative in lists with the full timestamp in a tooltip, absolute in
records. Server and client renders stay identical: the locale and the
current time come from props, never from the browser during render.

No text sits in a fixed width: Dutch runs longer than English.
