/** 当前运行的系统。浏览器预览里可以用 ?platform=windows / mac 切换，方便调界面。 */
const override = typeof window !== 'undefined' ? new URLSearchParams(window.location.search).get('platform') : null;

const detected = typeof navigator !== 'undefined' && /Mac/i.test(navigator.userAgent) ? 'mac' : 'windows';

export const platform: 'mac' | 'windows' = override === 'mac' || override === 'windows' ? override : detected;

export const isMac = platform === 'mac';
