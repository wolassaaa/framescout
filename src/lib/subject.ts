import type { Photo, Subject, SubjectPart } from "../api";

/** The parts of a score in the order they are shown, with what each can give a car (out of 100). */
const DEMO_WEIGHTS: Array<[SubjectPart["part"], number]> = [
  ["sharpness", 25],
  ["crisp", 30],
  ["size", 10],
  ["whole", 5],
  ["clear", 20],
  ["exposure", 10]
];

/**
 * A subject made up for the browser demo, where no detector runs: the score
 * follows the quick pass's sharpness and the box sits in the middle of the
 * frame. Null for a photo that has not been measured.
 */
export function demoSubject(photo: Pick<Photo, "score">): Subject | null {
  if (!photo.score) return null;
  const sharp = Math.min(1, Math.sqrt(Math.max(0, photo.score.sharpness)) / 50);
  const parts = DEMO_WEIGHTS.map(([part, weight]): SubjectPart => {
    const value = part === "sharpness" || part === "crisp" ? sharp : 1;
    return { part, value, points: weight * value, lost: weight * (1 - value) };
  });
  return {
    category: "car",
    score: Math.round(parts.reduce((sum, part) => sum + part.points, 0)),
    box: [0.3, 0.35, 0.4, 0.3],
    parts
  };
}

/** The parts that cost a photo the most, largest loss first: the reasons for its score. */
export function costliest(subject: Subject, count = 2): SubjectPart[] {
  return subject.parts
    .filter((part) => part.lost >= 3)
    .sort((a, b) => b.lost - a.lost)
    .slice(0, count);
}
