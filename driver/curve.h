// SPDX-License-Identifier: GPL-2.0
#include <linux/workqueue.h>
#include <linux/suspend.h>

static struct file *owner;
static ktime_t renewal;
static void watch_curve(struct work_struct *work);
static DECLARE_DELAYED_WORK(watchdog, watch_curve);

static bool safe_curve(void)
{
	unsigned int cpu = rpm(0x124), rear = rpm(0x122);
	unsigned int front = rpm(0x4e4), pump = rpm(0x120);
	u8 temp = readb(ec + 0x43e);

	return temp >= 15 && temp < 89 &&
		cpu >= 1550 && cpu <= 6000 && rear >= 1450 && rear <= 5000 &&
		front >= 300 && front <= 3000 && pump >= 2300 && pump <= 4200;
}

static bool control_ok(u8 cpu, u8 rear)
{
	return readb(ec + 0x4bf) == 17 && readb(ec + 0x47f) == 17 &&
		readb(ec + 0x4bc) == cpu && readb(ec + 0x47c) == rear;
}

static int stop_curve(void)
{
	int a = release_channel(0x4bc, 35);
	int b = release_channel(0x47c, 35);

	owner = NULL;
	return a ? a : b;
}

static void watch_curve(struct work_struct *work)
{
	mutex_lock(&guard);
	if (owner) {
		if (!ktime_before(ktime_get_boottime(), renewal) || !safe_curve())
			stop_curve();
		else
			schedule_delayed_work(&watchdog, msecs_to_jiffies(100));
	}
	mutex_unlock(&guard);
}

static int close_curve(struct inode *inode, struct file *file)
{
	int ret = 0;

	mutex_lock(&guard);
	if (owner == file)
		ret = stop_curve();
	mutex_unlock(&guard);
	return ret;
}

static int curve_pm(struct notifier_block *nb, unsigned long event, void *data)
{
	if (event == PM_SUSPEND_PREPARE || event == PM_HIBERNATION_PREPARE ||
	    event == PM_RESTORE_PREPARE) {
		mutex_lock(&guard);
		if (owner)
			stop_curve();
		mutex_unlock(&guard);
	}
	return NOTIFY_OK;
}

static struct notifier_block pm_hook = { .notifier_call = curve_pm };

static ssize_t curve_write(struct file *file, u8 op, u8 cpu, u8 rear)
{
	bool start = op == 3;
	int ret = -EBUSY;

	if (cpu < 30 || cpu > 43 || rear < 48 || rear > 72)
		return -EINVAL;
	if (!mutex_trylock(&guard))
		return -EBUSY;
	if (start) {
		if (owner || readb(ec + 0x4bf) != 1 || readb(ec + 0x47f) != 1 ||
		    readb(ec + 0x4bc) != 35 || readb(ec + 0x47c) != 35 ||
		    readb(ec + 0x132) > cpu + 2 || readb(ec + 0x131) > rear + 3 ||
		    !safe_curve())
			goto out;
		owner = file;
	} else if (owner != file) {
		ret = -ETIMEDOUT;
		goto out;
	} else if (!ktime_before(ktime_get_boottime(), renewal) || !safe_curve() ||
		   readb(ec + 0x4bf) != 17 || readb(ec + 0x47f) != 17) {
		goto fail;
	}
	if (readb(ec + 0x4bc) != cpu)
		writeb(cpu, ec + 0x4bc);
	if (readb(ec + 0x47c) != rear)
		writeb(rear, ec + 0x47c);
	if (start) {
		writeb(17, ec + 0x4bf);
		writeb(17, ec + 0x47f);
	}
	if (!control_ok(cpu, rear))
		goto fail;
	renewal = ktime_add_ms(ktime_get_boottime(), 2000);
	if (start)
		schedule_delayed_work(&watchdog, msecs_to_jiffies(100));
	ret = 3;
	goto out;
fail:
	stop_curve();
	ret = -EIO;
out:
	mutex_unlock(&guard);
	return ret;
}
