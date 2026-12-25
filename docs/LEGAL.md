# Running Slipway for others, and the law

This is not legal advice. Slipway comes with terms, a privacy policy and a data processing
agreement that describe what it does. **Have a lawyer in your country read them before you let
strangers in**, and again before you take money.

## Say who you are

Most countries want people to see who runs a service. Set these in `.env`:

| Setting | What goes there |
|---|---|
| `SLIPWAY_LEGAL_NAME` | Your full name, or the registered name of your company with its number |
| `SLIPWAY_LEGAL_ADDRESS` | A postal address in one line, not a P.O. box |
| `SLIPWAY_LEGAL_EMAIL` | An address that someone reads. Complaints, privacy requests and authorities come here |
| `SLIPWAY_LEGAL_COUNTRY` | The country whose law applies, usually yours |
| `SLIPWAY_LEGAL_OFFICER` | Name of the person for complaints and privacy, such as the grievance officer that India asks for |
| `SLIPWAY_LEGAL_HELPERS` | Every company that can get at the data, with what it does and where: `Example Hosting (servers, Germany); Example Mail (email, USA)` |

People then find everything under **Terms and privacy** and on the sign-in page, and agree
when they make an account. What they agreed to is stored word for word, with the time.

A server that strangers can sign up to does not start on a public address without this. One
that takes an invitation only warns.

### Your own texts

Put `terms.md`, `privacy.md` or `processing.md` into a folder, mount it into the container and
name it in `SLIPWAY_LEGAL_DIR`. Start from the ones in [server/legal](../server/legal). When you
change something that matters to people, set `SLIPWAY_LEGAL_DATE` to that day, such as
`2027-01-31`. Everyone is then asked again.

## What Slipway does by itself

| Right or duty | How |
|---|---|
| Seeing and correcting one's data | Your profile |
| Taking a copy | Your profile, **Download a copy**. Projects and organisations can be exported too |
| Being forgotten | Your profile, **Delete account**. The name also goes out of what others keep |
| Not getting emails | A link in every email that is not asked for, and the button of the mail program |
| Keeping no longer than needed | Sessions 14 days, notifications 90, pipeline logs 180, audit log two years |
| Cookies | Only one, to stay signed in, so no banner is needed |
| Naming open source parts | **Open source** on the sign-in page |

For people who can't do it themselves, and for content that has to go:

```sh
docker compose exec slipway slipway delete-account someone@example.com
docker compose exec slipway slipway delete-organisation acme
```

Both say what they would delete, and do it with `--yes` at the end.

## What only you can do

Before you start:

- [ ] Have the texts read by a lawyer.
- [ ] Look the name up in the trademark registers of the countries you sell to:
      [WIPO](https://branddb.wipo.int), [EUIPO](https://www.tmdn.org/tmview),
      [USPTO](https://tmsearch.uspto.gov), [India](https://tmrsearch.ipindia.gov.in).
- [ ] Sign the data processing agreement of your hosting and email companies. Most have one
      in their settings.
- [ ] Outside the EU or the UK, but with customers there? You may need a representative there
      (article 27 of the GDPR).
- [ ] Write down what data you use and why (article 30 of the GDPR). The table in the privacy
      policy is a good start.
- [ ] Copy the backups to another place, encrypted.
- [ ] Keep runners for pipelines on a computer of their own. See [PIPELINES.md](PIPELINES.md).

While it runs:

- [ ] Answer people who ask about their data within a month, for free.
- [ ] Answer reports of illegal content without delay, say what you decided and why, and keep
      a note of it.
- [ ] Update once a week or so: `git pull`, then as in [DEPLOY.md](DEPLOY.md#updating).

When data gets out:

- [ ] Stop it, and keep the logs.
- [ ] Tell the data protection authority within 72 hours in the EU and the UK. India asks for a
      report to CERT-In within 6 hours, and to the Data Protection Board.
- [ ] Tell your customers without delay, and the people concerned if it is dangerous for them.

Before you take money:

- [ ] Prices with taxes, an invoice for every payment, and a button that clearly says that
      ordering costs money.
- [ ] Cancelling has to be as easy as ordering.
- [ ] Consumers in the EU can withdraw for 14 days, and from June 2025 on, services sold to them
      have to be accessible (European Accessibility Act).

## Licences of other programs

- What Slipway is built with is under licences that allow selling it, as long as they are
  shown. After adding or updating packages, run `node scripts/licences.mjs`.
- **MongoDB** is under the SSPL. Using it behind Slipway is fine. Offering the database itself
  to customers is not, unless you publish everything you run it with.
- **Git** is under the GPL. Running it is fine. If you give the Docker image to others, you also
  have to offer them Git's source.
