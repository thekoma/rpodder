# rpodder-skipbot

Some rpodder servers analyse podcast audio to find segments that recur from episode to episode, such as intro and outro jingles. When they do, they fetch episodes with this User-Agent:

```
rpodder-skipbot/<version> (+https://github.com/thekoma/rpodder/blob/main/docs/bot.md)
```

This page says what that traffic is, in case you run a podcast or a hosting service and see it in your logs. rpodder is open source and self-hosted, so the traffic comes from many small independent servers, not from one company.

## What it fetches

- The episode audio file (the enclosure URL in your feed) of podcasts that at least one user of that rpodder server subscribes to. Podcasts nobody on the server subscribes to are not fetched.
- Once per episode per server. An episode is not downloaded again unless the server's operator asks for a new analysis or the analysis method changes.
- The newest few episodes (three by default) when a podcast is first analysed, then each new episode after the server sees it in your feed.
- Plain `GET` requests with `Accept-Encoding: identity`. The User-Agent carries no user or server identifier.

Your feed is fetched separately by the server's feed updater, with a different User-Agent (`rpodder/<version> (+https://github.com/thekoma/rpodder)`).

## How often, and how fast

By default a server downloads at most 2 GB per day, one episode at a time, at no more than 2 MB/s per transfer, and starts a random 0 to 60 minutes after it boots. Operators can lower all of this. Downloads are low priority and stop when the file is larger than the server's limit (512 MB by default).

## What is kept

The audio is decoded as it arrives and thrown away. It is never written to disk, cached or served to anyone, and the player in the web interface still plays your file straight from your servers. What the server keeps is a set of numeric fingerprints of each episode (a few hundred kilobytes per audio hour) and the time ranges it found to recur.

## Opting out

Block or refuse the `rpodder-skipbot` User-Agent. A `403` (or any other `4xx` except `429`) ends the analysis of that episode, and the server does not retry. The podcast keeps working normally in rpodder: it just has no markers. You don't need to contact anyone.

If you would rather we did something else, or you see behaviour that doesn't match this page, please open an issue at <https://github.com/thekoma/rpodder/issues>. We may have got something wrong and would like to fix it.

For the server side of this (settings, limits, privacy), see [Audio analysis](src/admin-guide/audio-analysis.md).
