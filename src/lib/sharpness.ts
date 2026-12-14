import type { Photo } from "../api";

/**
 * Whether the quick pass's suggestion still stands for a photo. A photo
 * kept by hand is the person's decision, so a suggestion against it is
 * dropped everywhere: filters, marks on the sheet.
 */
export const suggestionStands = (photo: Photo) => photo.flag !== 1;
