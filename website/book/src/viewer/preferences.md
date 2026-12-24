# Preferences

Open **Preferences** from the user menu. Your choices are kept in this
browser, so another browser or device starts from the defaults.

![The preferences page: theme, language, density, date format, time zone and single-key shortcuts](img/preferences.png)

[The same page in the dark theme](img/preferences-dark.png)

- **Theme:** light, dark, or the system's. The theme applies at once and is
  kept in the browser's own storage, so a page never flashes the wrong one.
- **Language:** English or Dutch.
- **Density:** how much space the lists and tables take.
- **Date format** and **time zone:** how dates are written, and the zone
  they are shown in. The site's zone (`site.time_zone`) comes first.
- **Purpose of use:** the purpose the viewer declares with each request, one
  of those the CDR lists, shown when it lists any. When the list does not
  read, the page says so and keeps the purpose you chose.
- **Single-key shortcuts:** whether a key on its own, such as `g` then `d`
  for the overview, moves you. The page lists every shortcut.

Press `?` on any page for the list of keyboard shortcuts.

![The confirmation that your preferences are saved in this browser](img/toast.png)

[The same page in the dark theme](img/toast-dark.png)

![The keyboard shortcuts dialog](img/shortcuts.png)

[The same page in the dark theme](img/shortcuts-dark.png)

## Your access

**See your access** on the Preferences page, or **Your access** in the command
menu (`/your-access`), shows who you are signed in as, how, and each scope of
your session in words. It helps you, and whoever supports you, see why the CDR
refuses something. A scope limits what the session may ask; the CDR decides
every request by your roles and its access policy.

The viewer reads a scope with the grammar the CDR enforces (SMART on openEHR,
ITS-REST 1.1.0). A scope that grammar does not know is shown as one the CDR
gives no meaning. A CDR account has no scopes. The page shows no token.
