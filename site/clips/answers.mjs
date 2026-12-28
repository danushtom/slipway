// What the AI says in the films. Made up, but only from what the app really sent.
export const answers = [
  {
    when: /Find in these notes what the team has to do/,
    answer({ members }) {
      const id = (name) => members.find((one) => one.name.startsWith(name))?.id ?? "";
      const items = [
        ["bug", "Booking confirmations end up in spam", "Two harbours told us so this week.", "Jonas", "Jonas looks at why our mails land in spam"],
        ["story", "Export the bookings of a season as a table", "The harbour office needs it before March.", "", "the office wants a table of all bookings before March"],
        ["task", "Ask the harbour office about prices for the winter", "", "Amara", "Amara asks them about winter prices"],
      ];
      return { items: items.map(([type, title, description, name, why]) => ({ type, title, description, assignee: name && id(name), why })) };
    },
  },
];
