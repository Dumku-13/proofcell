import { useEffect, useRef, useState, type UIEvent } from "react";

/**
 * Keeps a scrolling list at its newest item until the reader scrolls up, and
 * resumes when they return to the bottom.
 */
export function useFollowTail(count: number) {
  const ref = useRef<HTMLDivElement>(null);
  const [follow, setFollow] = useState(true);

  useEffect(() => {
    const element = ref.current;
    if (follow && element) element.scrollTop = element.scrollHeight;
  }, [count, follow]);

  const onScroll = (event: UIEvent<HTMLDivElement>) => {
    const { scrollHeight, scrollTop, clientHeight } = event.currentTarget;
    setFollow(scrollHeight - scrollTop - clientHeight < 24);
  };

  return { ref, follow, setFollow, onScroll };
}
