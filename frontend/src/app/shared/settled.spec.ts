import { settled } from './settled';

const resource = <T>(has: boolean, value: () => T) => ({ hasValue: () => has, value });

describe('settled', () => {
  it('is the value once there is one, even an empty body', () => {
    expect(settled(resource(true, () => ({ names: ['Oskar'] })))).toEqual({ names: ['Oskar'] });
    expect(settled(resource(true, () => null))).toBeNull();
  });

  it('is nothing while loading or failed, without reading the value that would throw', () => {
    const failed = resource(false, () => {
      throw new Error('Resource is currently in an error state');
    });
    expect(settled(failed)).toBeUndefined();
  });
});
