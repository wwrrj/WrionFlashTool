/** 把后端的错误信息翻译成新手能看懂的一句话和下一步该做什么；原始信息仍会显示在“技术详情”里。 */
export interface ErrorAdvice {
  title: string;
  steps: string[];
  /** 解决办法需要重新插拔数据线，此时不能再提示“别拔线”。 */
  replug?: boolean;
}

const RULES: { test: RegExp; advice: ErrorAdvice }[] = [
  {
    // fastboot 传输途中断开时的原始报错，以及数据线自检的结论
    test: /(write to|read from) device failed|status (read|write) failed|data (transfer|write|read) fail|too many links|数据线连接不稳定|可能是数据线接触不良/i,
    advice: {
      title: '数据线断了一下',
      steps: ['换一根能传数据的线，最好是原装线；直接插电脑本身的 USB 口，不要用扩展坞', '手机应该还停在 FASTBOOT 画面。不用重启它，重新插紧数据线', '然后点重试，会从头再刷一遍，不影响结果'],
      replug: true,
    },
  },
  {
    test: /lock state|device is locked|not allowed in lock/i,
    advice: { title: '手机还没有解锁 Bootloader', steps: ['手机拒绝了写入。需要先按手机厂商的流程解锁，再回来刷入', '解锁会清空手机数据，解锁前请先备份'] },
  },
  {
    test: /防回滚|anti rollback/i,
    advice: { title: '刷机包版本太旧，已经拦下', steps: ['换一个更新的刷机包再试', '不要用其他工具强行刷入，防回滚版本更低的系统会让手机无法开机'] },
  },
  {
    test: /机型不匹配/,
    advice: { title: '这个刷机包不是给这台手机的', steps: ['核对手机型号，重新下载对应的刷机包', '连了多台手机时，回到“连接手机”选对那一台'] },
  },
  {
    test: /缺少 USB 驱动|安装驱动/,
    advice: { title: '电脑缺少 USB 驱动', steps: ['回到“连接手机”，点“安装驱动”', '装好后重新插拔数据线，再点重试'], replug: true },
  },
  {
    test: /找不到手机|未发现设备|超时|未处于 fastboot|未处于/,
    advice: { title: '电脑暂时找不到手机', steps: ['检查数据线两端是否插紧，换一个 USB 口（不要用扩展坞）', '看一眼手机屏幕，应该停在 FASTBOOT 画面', '重新连好后点重试'], replug: true },
  },
  {
    test: /空间不足|no space left|os error 112/i,
    advice: { title: '电脑磁盘空间不够', steps: ['清理出更多空间，或把刷机包换到空间更大的磁盘', '然后点重试'] },
  },
  {
    test: /校验失败|校验未通过|损坏|缺少镜像|文件不存在|找不到文件/,
    advice: { title: '刷机包文件可能不完整', steps: ['重新下载刷机包，下载完成后再试', '解压过程被打断过的话，重新解压一次'] },
  },
];

export function explainError(message: string): ErrorAdvice {
  return RULES.find((r) => r.test.test(message))?.advice
    ?? { title: '操作没有完成', steps: ['先点一次重试，偶发的连接问题通常这样就能解决', '仍然失败的话，打开日志，复制后发给刷机包作者'] };
}
