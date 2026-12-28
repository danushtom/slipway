const LONGEST_SIDE = 2200;
const MOST = 8 * 1024 * 1024;

function base64(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",", 2)[1] ?? "");
    reader.onerror = () => reject(new Error("The file can't be read."));
    reader.readAsDataURL(file);
  });
}

/** Makes a file ready for the AI. Photos are made smaller first, which also drops what cameras
 *  save along with them, such as the place. */
export async function prepareFile(file: File): Promise<{ type: string; data: string }> {
  if (file.type === "application/pdf") {
    if (file.size > MOST) throw new Error("The PDF is larger than 8 MB.");
    return { type: file.type, data: await base64(file) };
  }
  const picture = await createImageBitmap(file).catch(() => {
    throw new Error("Choose a PDF, or a photo as JPG, PNG or WebP.");
  });
  const scale = Math.min(1, LONGEST_SIDE / Math.max(picture.width, picture.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(picture.width * scale);
  canvas.height = Math.round(picture.height * scale);
  const context = canvas.getContext("2d")!;
  context.fillStyle = "#fff";
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.imageSmoothingQuality = "high";
  context.drawImage(picture, 0, 0, canvas.width, canvas.height);
  picture.close();
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.88));
  if (!blob) throw new Error("The picture could not be prepared.");
  return { type: "image/jpeg", data: await base64(blob) };
}
