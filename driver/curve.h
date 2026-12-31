// SPDX-License-Identifier: GPL-2.0
#include <linux/suspend.h>
#include <linux/workqueue.h>

static struct file *owner;
static ktime_t renewal, ramp_deadline, pump_deadline;
static void watch_curve(struct work_struct *work);
static DECLARE_DELAYED_WORK(watchdog, watch_curve);

static bool safe_curve(bool starting) {
  unsigned int cpu = rpm(0x124), rear = rpm(0x122);
  unsigned int front = rpm(0x4e4), pump = rpm(0x120);
  u8 temp = readb(ec + 0x43e);

  /* RAPL can detect load before firmware has spun up the fans and pump. */
  ktime_t now = ktime_get_boottime();
  bool ramp = starting || ktime_before(now, ramp_deadline);
  bool warming = starting || ktime_before(now, pump_deadline);

  return temp >= 15 && temp < 89 && cpu >= (ramp ? 500 : 1550) && cpu <= 6000 &&
         rear >= (ramp ? 750 : 1450) && rear <= 5000 && front >= 300 &&
         front <= 3000 && pump >= (warming ? 1400 : 2300) && pump <= 4200;
}

static bool control_ok(u8 cpu, u8 rear, u8 front) {
  return readb(ec + 0x4bf) == 17 && readb(ec + 0x47f) == 17 &&
         readb(ec + 0x4bc) == cpu && readb(ec + 0x47c) == rear &&
         readb(ec + 0x4ff) == 17 && readb(ec + 0x4fc) == front;
}

/* Only the power-triggered curve owns the pump. Never accept a raw pump duty.
 */
static u8 pump_command;

static int release_pump(void) {
  int ret;

  if (!pump_command)
    return 0;
  ret = release_channel(0x43c, 100);
  if (!ret)
    pump_command = 0;
  return ret;
}

static int start_pump(void) {
  u8 actual = readb(ec + 0x130);

  if (actual < 30 || actual > 100 || readb(ec + 0x43f) != 1 ||
      readb(ec + 0x43c) != 100)
    return 0;
  pump_deadline = ktime_add_ms(ktime_get_boottime(), 9000);
  pump_command = clamp_t(int, actual + 6, 46, 100);
  if (readb(ec + 0x43e) >= 80)
    pump_command = 100;
  writeb(pump_command, ec + 0x43c);
  if (readb(ec + 0x43c) != pump_command)
    return -EIO;
  writeb(17, ec + 0x43f);
  return readb(ec + 0x43f) == 17 ? 0 : -EIO;
}

static bool pump_ok(void) {
  return !pump_command ||
         (readb(ec + 0x43f) == 17 && readb(ec + 0x43c) == pump_command);
}

static int advance_pump(void) {
  if (!pump_ok())
    return -EIO;
  if (!pump_command || pump_command == 100)
    return 0;
  pump_command = min_t(int, 100, pump_command + 6);
  if (readb(ec + 0x43e) >= 80)
    pump_command = 100;
  writeb(pump_command, ec + 0x43c);
  return readb(ec + 0x43c) == pump_command ? 0 : -EIO;
}

static int stop_curve(void) {
  int a = release_channel(0x4bc, 35);
  int b = release_channel(0x47c, 35);
  int c = release_channel(0x4fc, 30);
  int d = release_pump();

  owner = NULL;
  return a ?: b ?: c ?: d;
}

static void watch_curve(struct work_struct *work) {
  mutex_lock(&guard);
  if (owner) {
    if (!ktime_before(ktime_get_boottime(), renewal) || !safe_curve(false) ||
        !pump_ok())
      stop_curve();
    else
      schedule_delayed_work(&watchdog, msecs_to_jiffies(100));
  }
  mutex_unlock(&guard);
}

static int close_curve(struct inode *inode, struct file *file) {
  int ret = 0;

  /* A telemetry descriptor never owns the curve. Pulses hold guard for up to
   * 30s. */
  if (!(file->f_mode & FMODE_WRITE))
    return 0;
  mutex_lock(&guard);
  if (owner == file)
    ret = stop_curve();
  mutex_unlock(&guard);
  return ret;
}

static int curve_pm(struct notifier_block *nb, unsigned long event,
                    void *data) {
  if (event == PM_SUSPEND_PREPARE || event == PM_HIBERNATION_PREPARE ||
      event == PM_RESTORE_PREPARE) {
    mutex_lock(&guard);
    if (owner)
      stop_curve();
    mutex_unlock(&guard);
  }
  return NOTIFY_OK;
}

static struct notifier_block pm_hook = {.notifier_call = curve_pm};

static ssize_t curve_write(struct file *file, u8 op, u8 cpu, u8 rear,
                           u8 front) {
  bool start = op == 3 || op == 5;
  int ret = -EBUSY;

  if (cpu < 10 || cpu > 60 || rear < 31 || rear > 90 || front < 18 ||
      front > 40)
    return -EINVAL;
  if (!mutex_trylock(&guard))
    return -EBUSY;
  if (start) {
    if (owner || pump_command || readb(ec + 0x4bf) != 1 ||
        readb(ec + 0x47f) != 1 || readb(ec + 0x4ff) != 1 ||
        readb(ec + 0x4fc) != 30 || readb(ec + 0x133) > front ||
        readb(ec + 0x4bc) != 35 || readb(ec + 0x47c) != 35 ||
        readb(ec + 0x132) > cpu || readb(ec + 0x131) > rear ||
        !safe_curve(true))
      goto out;
    ramp_deadline = ktime_add_ms(ktime_get_boottime(), 10000);
    pump_deadline = ktime_add_ms(ktime_get_boottime(), 22000);
    owner = file;
  } else if (owner != file) {
    ret = -ETIMEDOUT;
    goto out;
  } else if (!ktime_before(ktime_get_boottime(), renewal) ||
             !safe_curve(false) || readb(ec + 0x4bf) != 17 ||
             readb(ec + 0x47f) != 17 || readb(ec + 0x4ff) != 17) {
    goto fail;
  }
  if (!start && (cpu < 30 || rear < 48) &&
      (!ktime_before(ktime_get_boottime(), ramp_deadline) ||
       cpu < readb(ec + 0x4bc) || rear < readb(ec + 0x47c)))
    goto fail;
  if (readb(ec + 0x4bc) != cpu)
    writeb(cpu, ec + 0x4bc);
  if (readb(ec + 0x47c) != rear)
    writeb(rear, ec + 0x47c);
  if (readb(ec + 0x4fc) != front)
    writeb(front, ec + 0x4fc);
  if (start) {
    writeb(17, ec + 0x4ff);
    writeb(17, ec + 0x4bf);
    writeb(17, ec + 0x47f);
  }
  if ((op == 5 && start_pump()) || (!start && advance_pump()) ||
      !control_ok(cpu, rear, front))
    goto fail;
  renewal = ktime_add_ms(ktime_get_boottime(), 2000);
  if (start)
    schedule_delayed_work(&watchdog, msecs_to_jiffies(100));
  ret = 4;
  goto out;
fail:
  stop_curve();
  ret = -EIO;
out:
  mutex_unlock(&guard);
  return ret;
}
