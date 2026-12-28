# The Gallery

The Gallery reads chapters from manga sites into a series. A site's chapter becomes a numbered chapter of the series, made only once every page is in, and from there it's like any other chapter: Review, Send, Write, letter and export.

It's Koharu's gallery (added in Koharu 0.99), built for the fork's series. The site readers are Koharu's, without Kindle JP.

## Turning it on

The Gallery is off on a first run. Turn it on in **Settings → Features**, *Gallery: chapters from manga sites*.

While it's off, there is no Gallery in the series list, no *From a site* in Add chapter, no site link or site chapters on a series home, and no Gallery page in Settings. No site is asked anything, and Koharu's built-in browser reaches only Koharu itself. Turning it off keeps a series' and its chapters' site addresses in `series.json`, so they're there again when it's turned back on.

Turned on, the Gallery and its places show at once. Signing in to a site needs a restart: Koharu's browser decides at startup whether it may reach hosts other than Koharu, and with the Gallery on it may reach any, so a sign-in window can load its site.

## The sites

| Site | Lists | Sign-in |
|---|---|---|
| pixiv Comic | Popular, Latest | Optional |
| カドコミ (Comic Walker) | Popular, Latest | Optional |
| ガンガンONLINE | Ongoing | None |
| 少年ジャンプ＋ | Latest, Ongoing | Optional |
| となりのヤングジャンプ | Ongoing | None |
| コミックDAYS | Ongoing | Optional |
| サンデーうぇぶり | Ongoing | None |
| webアクション | Ongoing | Optional |
| ゼノンプラス | Ongoing | Optional |
| マグコミ | Ongoing | Optional |
| くらげバンチ | Ongoing | Optional |
| コミックガルド | Ongoing | Optional |
| コミック アース・スター | Ongoing | Optional |
| コミックトレイル | Ongoing | None |
| 一迅プラス | Ongoing | Optional |
| FEEL web | Ongoing | None |
| COMIC Y-OURS | Ongoing | None |
| COMIC OGYAAA!! | Ongoing | None |
| OUR FEEL | Ongoing | None |
| まんがタイムSquare | Ongoing | None |
| Seasons | Ongoing | None |
| WEBTOON | Popular | None |
| 네이버 웹툰 (Naver Webtoon) | Popular | Optional |

Kindle JP, which Koharu also reads, is left out: its reader decrypts the pages Amazon protects. Every site here serves its pages to your account as they are.

## Finding a series

**Gallery**, at the top of the series list, opens the gallery page. Its search box searches every site at once, or the one picked beside it, and shows a row for each site that finds something. A quiet line at the end names the sites that found nothing or didn't answer, with *Check again*. Paste a series' or a chapter's address instead to open it directly.

Without a search, the page shows **Your series**, the series linked to a site, each with how many more chapters its site has, if any, then each site's lists. **See all** opens a list whole. Each list is kept for five minutes, so coming back doesn't ask the sites again.

## Starting a series from a site

A series' page in the gallery lists its chapters, each *Free* or *Locked*. A locked chapter is paid or not free yet: sign in to the site with an account that has it.

- **New series from this** makes a series linked to the page, with the site's title and cover filled in. Type the English title if you have it. A box adds the site's first free chapter too. The new series' home then opens with the site's chapters listed.
- **Link to a series you have…** links a series you already made to the page instead.
- A series already linked to the page shows **In Koharu as** its title, and each chapter it has shows the ID it's in the series as.

## A linked series' chapters

A series home lists its site's chapters after the series' last chapter, in one line at the end of the chapter list: *3 more on* the site. The home asks the site when it opens, at launch too if it's the series showing, and keeps the answer for five minutes; *Check again* asks sooner. Open it to see each one, checked, with the ID it would be added as. A number in kanji counts too, and a circled number after it is the part: 第二十八章 ⑩ is added as ch28.10. A chapter whose title gives no number gets a guessed ID, counting on from the one before, and says so. Edit any ID, uncheck what you don't want, and **Add** them: they're added one at a time in ID order, and leaving the page doesn't stop them. **Stop after this one** stops once the chapter being added is in; one that fails stays with *Try again*. Chapters the site has before your last one aren't counted as more, but are listed below them.

To link a series to its page on a site, or change or remove the link, use the series' **⋯** menu. Linking shows which of your chapters match the site's, by their address or the number in the site's titles. Removing the link leaves each chapter its own address, so linking again matches them.

**Add chapter** has **From a site** too: pick a chapter of the series' site, or paste a link to another. The chapter opens once every page is in.

A chapter is never part-made: if a page fails or you cancel, the series stays as it was.

## Signing in to a site

Open **Settings → Gallery**. **Sign in** opens the site's own sign-in page in a window of its own; the sites on GigaViewer, such as 少年ジャンプ＋, open their front page, whose header signs in. Close the window when you're done. pixiv Comic then shows *Signed in as* and the account; the other sites can't say who is signed in, so their row offers both **Sign in** and **Sign out**. **Sign out** clears every cookie of that site.

Some sites ask for a robot check before they list chapters. *Open the check* opens it in a window of its own, and once you've passed it and closed the window, the site is asked again.

> Koharu never sees your password. A site's sign-in lives in Koharu's built-in browser, and the Gallery's requests to that site carry it, as your browser's would. Each site's terms apply to what you read and translate.
