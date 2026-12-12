import { useEffect, useState } from "react";

import { rateServices, type Rating, type Services } from "./api";

/** The rating `services` would have (with unsaved outsider `marks`),
 * rated 300ms after they stop changing. */
export function useDraftRating(services: Services, marks?: Record<string, boolean>): Rating | null {
  const [rating, setRating] = useState<Rating | null>(null);
  const key = JSON.stringify([services, marks ?? {}]);
  useEffect(() => {
    let current = true;
    const t = setTimeout(() => {
      const [s, m] = JSON.parse(key) as [Services, Record<string, boolean>];
      rateServices(s, m).then(
        (r) => current && setRating(r),
        () => current && setRating(null),
      );
    }, 300);
    return () => {
      current = false;
      clearTimeout(t);
    };
  }, [key]);
  return rating;
}
