/** "Customer Portal" becomes "CP", and "Website" becomes "WEBS". */
export function suggestKey(name: string) {
  const words = name.toUpperCase().replace(/[^A-Z0-9 ]/g, "").replace(/^[0-9 ]+/, "").split(" ").filter(Boolean);
  return words.length > 1 ? words.map((w) => w[0]).join("").slice(0, 6) : (words[0] ?? "").slice(0, 4);
}

/** "Café & Söhne Ltd." becomes "cafe-sohne-ltd". */
export function suggestSlug(name: string) {
  const plain = name.normalize("NFD").replace(/\p{Mark}/gu, "").toLowerCase();
  return plain.replace(/[^a-z0-9]+/g, "-").slice(0, 40).replace(/^-+|-+$/g, "");
}
