import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { fetchClient } from "@/lib/api-client";
import type { components } from "@/types/api";
import { Button } from "@/components/ui/button";

type Match = components["schemas"]["Match"];

/**
 * "Convert to tournament" for a match that hasn't started: opens a rotating
 * tournament whose pool is the players who have joined, with no rounds yet,
 * and cancels this match. Two-step confirm, then straight to the tournament.
 */
export function ConvertScheduledMatch({ match }: { match: Match }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [confirming, setConfirming] = useState(false);

  const convert = useMutation({
    mutationFn: async () => {
      const { data, error } = await fetchClient.POST(
        "/matches/{match_id}/convert-to-open-tournament",
        {
          params: { path: { match_id: match.id } },
        },
      );
      if (error || !data)
        throw new Error(
          typeof error === "string"
            ? error
            : "Could not convert this match to a tournament",
        );
      return data;
    },
    onSuccess: (tournament) => {
      queryClient.invalidateQueries({ queryKey: ["match"] });
      queryClient.invalidateQueries({ queryKey: ["feed"] });
      navigate(`/tournaments/${tournament.id}`);
    },
  });

  if (!confirming) {
    return (
      <Button
        variant="outline"
        className="text-sm"
        onClick={() => setConfirming(true)}
      >
        Convert to tournament
      </Button>
    );
  }

  return (
    <div className="rounded-2xl border border-border bg-card p-4">
      <p className="text-sm font-medium">Convert to a tournament?</p>
      <p className="mt-0.5 text-xs text-muted-foreground">
        Everyone who has joined becomes a player in a new tournament, where you
        add each round and pick its teams when you're ready. Invited players who
        haven't joined aren't carried over. This match will be cancelled.
      </p>
      {convert.isError && (
        <p className="mt-1 text-xs text-destructive">{convert.error.message}</p>
      )}
      <div className="mt-3 flex gap-2">
        <Button
          size="sm"
          disabled={convert.isPending}
          onClick={() => convert.mutate()}
        >
          {convert.isPending ? "Converting…" : "Convert"}
        </Button>
        <Button
          variant="outline"
          size="sm"
          disabled={convert.isPending}
          onClick={() => setConfirming(false)}
        >
          Not now
        </Button>
      </div>
    </div>
  );
}
