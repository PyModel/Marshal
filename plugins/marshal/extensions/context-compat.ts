export type ContextMessageMarker = Readonly<{
  type?: string;
  role?: string;
  customType?: string;
}>;

type CompatibleSessionManager = {
  buildSessionContext?: () =>
    | { messages: readonly ContextMessageMarker[] }
    | Promise<{ messages: readonly ContextMessageMarker[] }>;
  buildContextEntries?: () =>
    | readonly ContextMessageMarker[]
    | Promise<readonly ContextMessageMarker[]>;
};

export async function contextMessages(
  sessionManager: unknown,
): Promise<readonly ContextMessageMarker[] | undefined> {
  // Context inspection is advisory. If a runtime changes its session-manager
  // API or temporarily cannot build context, return undefined: "unknown" is not
  // "the rules are absent", and the caller has other records to consult.
  if (sessionManager === null || typeof sessionManager !== "object") {
    return undefined;
  }

  const compatible = sessionManager as CompatibleSessionManager;

  try {
    if (typeof compatible.buildSessionContext === "function") {
      const messages = (await compatible.buildSessionContext()).messages;
      return Array.isArray(messages) ? messages : undefined;
    }

    if (typeof compatible.buildContextEntries === "function") {
      const entries = await compatible.buildContextEntries();
      return Array.isArray(entries) ? entries : undefined;
    }
  } catch {
    return undefined;
  }

  return undefined;
}

/** The customType of each message that is one of the given marker types. */
export function markersIn<T extends string>(
  messages: readonly ContextMessageMarker[],
  markerTypes: readonly T[],
): T[] {
  return messages
    .filter(
      (message) =>
        message.role === "custom" || message.type === "custom_message",
    )
    .map((message) => message.customType as T)
    .filter((customType) => markerTypes.includes(customType));
}
