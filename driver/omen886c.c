// SPDX-License-Identifier: GPL-2.0
#include <linux/dmi.h>
#include <linux/fs.h>
#include <linux/io.h>
#include <linux/miscdevice.h>
#include <linux/module.h>

static void __iomem *ec;

static unsigned int rpm(unsigned int offset) {
  unsigned int high = readb(ec + offset);
  unsigned int low = readb(ec + offset + 1);

  if (high != readb(ec + offset))
    return 0;
  return (high << 8) | low;
}

static ssize_t snapshot(struct file *file, char __user *dst, size_t count,
                        loff_t *pos) {
  char buf[160];
  int len;

  if (*pos)
    return 0;
  len = scnprintf(
      buf, sizeof(buf), "%u %u %u %u %u %u %u %u %u %u %u %u %u %u %u %u %u\n",
      rpm(0x124), rpm(0x122), rpm(0x4e4), rpm(0x120), readb(ec + 0x43e),
      readb(ec + 0x4bc), readb(ec + 0x4bf), readb(ec + 0x47c),
      readb(ec + 0x47f), readb(ec + 0x132), readb(ec + 0x131),
      readb(ec + 0x4fc), readb(ec + 0x4ff), readb(ec + 0x133),
      readb(ec + 0x43c), readb(ec + 0x43f), readb(ec + 0x130));
  if (count < len)
    return -EINVAL;
  return simple_read_from_buffer(dst, count, pos, buf, len);
}

#include "pulse.h"

static const struct file_operations ops = {
    .owner = THIS_MODULE,
    .read = snapshot,
    .write = pulse,
    .release = close_curve,
};

static struct miscdevice device = {
    .minor = MISC_DYNAMIC_MINOR,
    .name = "omen886c",
    .fops = &ops,
    .mode = 0600,
};

static int __init omen_init(void) {
  int ret;

  if (!dmi_match(DMI_SYS_VENDOR, "HP") || !dmi_match(DMI_BOARD_NAME, "886C") ||
      !dmi_match(DMI_BIOS_VERSION, "F.10") ||
      !dmi_match(DMI_PRODUCT_NAME, "OMEN 30L Desktop GT13-1xxx"))
    return -ENODEV;
  ec = ioremap(0xfe0d0000, 0x1000);
  if (!ec)
    return -ENOMEM;
  ret = register_pm_notifier(&pm_hook);
  if (!ret) {
    ret = misc_register(&device);
    if (ret)
      unregister_pm_notifier(&pm_hook);
  }
  if (ret)
    iounmap(ec);
  return ret;
}

static void __exit omen_exit(void) {
  misc_deregister(&device);
  unregister_pm_notifier(&pm_hook);
  cancel_delayed_work_sync(&watchdog);
  iounmap(ec);
}

module_init(omen_init);
module_exit(omen_exit);
MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("HP 886C F.10 bounded fan control and telemetry");
