/**
 * A resource's value, or `undefined` while it has none: still loading, or
 * failed, where reading `value()` throws and takes the template down with it.
 */
export function settled<T>(resource: { hasValue(): boolean; value(): T }): T | undefined {
  return resource.hasValue() ? resource.value() : undefined;
}
