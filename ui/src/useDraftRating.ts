import { useEffect, useState } from "react";

import { rateServices, type Rating, type Services } from "./api";

/** The rating `services` would have, rated 300ms after they stop changing. */
export function useDraftRating(services: Services): Rating | null {
  const [rating, setRating] = useState<Rating | null>(null);
  const key = JSON.stringify(services);
  useEffect(() => {
    let current = true;
    const t = setTimeout(() => {
      rateServices(JSON.parse(key)).then(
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
