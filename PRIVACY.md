# Privacy

Kron is a desktop app. It has no account, no server of its own and no
analytics. This page lists everything it keeps and everything it sends.

## What stays on your computer

- **Your documents and facts, the jobs and your résumés** are kept in SQLite
  files in your data folder: `~/.local/share/kron` on Linux,
  `~/Library/Application Support/kron` on macOS and `%APPDATA%\kron` on
  Windows. Deleting that folder deletes all of it except the keys.
- **API keys and ChatGPT sign-in tokens** are kept in your system's keyring.
  They are never written to the database.
- **What an AI model was sent and what it answered** isn't stored or logged.
  For each run, Kron keeps only the task, the model, the time taken, the
  token counts and the cost.

## What is sent, and where

**To the AI service you set up**, and only when you ask Kron to find your
facts or write a résumé. This is the provider whose API key you added, your
ChatGPT account, or a server on your own computer.
- The text of the document or the facts the task needs, and the job's
  description.
- Before anything is sent, every way your name is written is replaced by a
  made-up name, which you can change under Settings → Privacy. Your emails,
  phone numbers, links and usernames are replaced by placeholders such as
  `[EMAIL_1]`. Before a document is sent, you see what will be hidden, and
  you can keep any of it or hide more.
- Company and school names are sent as written.
- The AI service's own privacy policy covers what it does with the text.

**To OpenAI, when you continue with ChatGPT:** the sign-in itself, and a
registration that names this computer with a random ID. Nothing about you
is in it.

**To GitHub, on start:** a request asking for Kron's latest release, to tell
you when a new version is out. It sends nothing about you or your data;
GitHub sees your IP address, as with any web request. To turn it off, go to
Settings → Privacy → Check for updates.

Nothing else leaves your computer.

## Free credits

Kron has no server today. If free AI credits are added, they will go through
a Kron relay. Before that happens, this page will say exactly what passes
through the relay and what it keeps.
