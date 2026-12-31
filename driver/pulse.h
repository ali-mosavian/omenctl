// SPDX-License-Identifier: GPL-2.0
#include <linux/delay.h>
#include <linux/ktime.h>
#include <linux/mutex.h>

static DEFINE_MUTEX(guard);

static bool healthy(const unsigned int *base, bool reducing) {
  static const unsigned int offsets[] = {0x124, 0x122, 0x4e4, 0x120};
  unsigned int i, speed;
  u8 temp = readb(ec + 0x43e);

  if (temp < 15 || temp >= (reducing ? 70 : 88))
    return false;
  for (i = 0; i < ARRAY_SIZE(offsets); i++) {
    speed = rpm(offsets[i]);
    if (speed < 300 || speed > 6500 || speed * 10 < base[i] * 9)
      return false;
  }
  return true;
}

static int release_channel(unsigned int reg, u8 saved) {
  int ret = 0;

  writeb(readb(ec + reg + 3) & ~BIT(4), ec + reg + 3);
  if (readb(ec + reg + 3) & BIT(4)) {
    writeb(0xff, ec + reg);
    writeb(readb(ec + reg + 3) & ~BIT(4), ec + reg + 3);
  }
  if (readb(ec + reg + 3) & BIT(4)) {
    pr_crit("omen886c: failed to release override\n");
    ret = -EIO;
  } else {
    writeb(saved, ec + reg);
    if (readb(ec + reg) != saved)
      ret = -EIO;
  }
  return ret;
}

#include "curve.h"

static ssize_t pulse(struct file *file, const char __user *src, size_t count,
                     loff_t *pos) {
  u8 req[4], saved, mode, duty, initial;
  bool cpu, reducing;
  unsigned int reg;
  unsigned int base[4];
  ktime_t end;
  ssize_t ret = -EBUSY;

  if ((count != 3 && count != 4) || copy_from_user(req, src, count))
    return -EINVAL;
  if (req[0] >= 3 && req[0] <= 5)
    return count == 4 ? curve_write(file, req[0], req[1], req[2], req[3])
                      : -EINVAL;
  if (count != 3)
    return -EINVAL;
  cpu = req[0] == 1;
  duty = req[1];
  if ((!cpu && req[0] != 2) || duty < 35 || duty > 100 || !req[2] ||
      req[2] > 30)
    return -EINVAL;
  if (!mutex_trylock(&guard))
    return -EBUSY;
  if (owner)
    goto out;
  reg = cpu ? 0x4bc : 0x47c;
  base[0] = rpm(0x124);
  base[1] = rpm(0x122);
  base[2] = rpm(0x4e4);
  base[3] = rpm(0x120);
  saved = readb(ec + reg);
  mode = readb(ec + reg + 3);
  initial = readb(ec + (cpu ? 0x132 : 0x131));
  reducing = duty < initial;
  if (initial < 10 || initial > 100 || initial > duty + 5 || saved != 35 ||
      mode != 1 || !healthy(base, reducing))
    goto out;

  end = ktime_add_ms(ktime_get_boottime(), req[2] * 1000);
  writeb(duty, ec + reg);
  if (readb(ec + reg) != duty) {
    ret = -EIO;
    goto restore;
  }
  writeb(mode | BIT(4), ec + reg + 3);
  ret = count;
  while (ktime_before(ktime_get_boottime(), end)) {
    if (!healthy(base, reducing) || readb(ec + reg + 3) != (mode | BIT(4)) ||
        readb(ec + reg) != duty) {
      ret = -EIO;
      break;
    }
    if (msleep_interruptible(50)) {
      ret = -EINTR;
      break;
    }
  }
restore:
  if (release_channel(reg, saved))
    ret = -EIO;
out:
  mutex_unlock(&guard);
  return ret;
}
