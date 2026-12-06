import type { Destination, FinishPlan, FinishReport, LabelNames, Photo, Problem, UndoReport } from "../api";

/** The rejects can go to the Recycle Bin: there are some, and their volume has a bin. */
export const canRecycle = (plan: FinishPlan) => plan.recycleFiles > 0 && plan.recycleRefused === null;

/** There are marks to write and the volume may be written to. */
export const canWriteSidecars = (plan: FinishPlan) => plan.sidecars > 0 && plan.writeRefused === null;

/** What confirming would actually do, given what the user ticked. */
export function finishActions(plan: FinishPlan, wantRecycle: boolean, wantSidecars: boolean) {
  const recycle = wantRecycle && canRecycle(plan);
  const writeSidecars = wantSidecars && canWriteSidecars(plan);
  return { recycle, writeSidecars, any: recycle || writeSidecars };
}

/** A run that left something for the user to read. */
export const finishHadProblems = (report: FinishReport) =>
  report.lost.length > 0 ||
  report.recycleFailed.length > 0 ||
  report.sidecarFailed.length > 0 ||
  report.recycleSkipped > 0 ||
  report.recycleRefused !== null ||
  report.writeRefused !== null;

export const undoHadProblems = (report: UndoReport) => report.notRestored.length > 0 || report.sidecarsKept.length > 0;

/** The first few problems and how many more there are. */
export function firstProblems(problems: Problem[], limit = 5): { shown: Problem[]; more: number } {
  return { shown: problems.slice(0, limit), more: Math.max(0, problems.length - limit) };
}

const LABEL_NAMES_KEY = "framescout-label-names";

/** The label language chosen last time; Chinese until the user says otherwise. */
export function storedLabelNames(storage: Pick<Storage, "getItem"> | undefined = globalThis.localStorage): LabelNames {
  try {
    return storage?.getItem(LABEL_NAMES_KEY) === "english" ? "english" : "chinese";
  } catch {
    return "chinese";
  }
}

export function storeLabelNames(names: LabelNames, storage: Pick<Storage, "setItem"> | undefined = globalThis.localStorage) {
  try {
    storage?.setItem(LABEL_NAMES_KEY, names);
  } catch {
    // Storage may be unavailable; the choice still holds for this run.
  }
}

const DESTINATION_KEY = "framescout-finish-destination";

/** Where rejects went last time; the holding folder until the user picks the Recycle Bin. */
export function storedDestination(storage: Pick<Storage, "getItem"> | undefined = globalThis.localStorage): Destination {
  try {
    return storage?.getItem(DESTINATION_KEY) === "recycle-bin" ? "recycle-bin" : "holding";
  } catch {
    return "holding";
  }
}

export function storeDestination(destination: Destination, storage: Pick<Storage, "setItem"> | undefined = globalThis.localStorage) {
  try {
    storage?.setItem(DESTINATION_KEY, destination);
  } catch {
    // Storage may be unavailable; the choice still holds for this run.
  }
}

/** The bin's own limits: with one of these, the holding folder still works. */
export const binIsTheObstacle = (plan: FinishPlan) =>
  plan.recycleRefused === "bin-disabled" ||
  plan.recycleRefused === "too-large" ||
  plan.recycleRefused === "bin-full" ||
  plan.recycleRefused === "no-recycle-bin";

/**
 * The plan for the browser demo, counted the way the desktop core counts it.
 * RAW and sidecar sizes are not known there, so the size is the JPEGs alone.
 */
export function demoPlan(photos: Photo[]): FinishPlan {
  const plan: FinishPlan = {
    kept: 0,
    rejected: 0,
    unflagged: 0,
    recycleFiles: 0,
    recycleBytes: 0,
    recycleRefused: null,
    missing: 0,
    sidecars: 0,
    sidecarsExisting: 0,
    jpegOnly: 0,
    writeRefused: null,
    token: "demo"
  };
  for (const photo of photos) {
    if (photo.flag === -1) {
      plan.rejected += 1;
      plan.recycleFiles += photo.rawPath ? 2 : 1;
      plan.recycleBytes += photo.fileSize;
      continue;
    }
    if (photo.flag === 1) plan.kept += 1;
    else plan.unflagged += 1;
    const marked = photo.flag === 1 || photo.rating > 0 || photo.color !== null;
    if (!marked) continue;
    if (photo.rawPath) plan.sidecars += 1;
    else plan.jpegOnly += 1;
  }
  return plan;
}
